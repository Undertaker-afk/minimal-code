//! The providers' brand logos from Models.dev, kept in memory for this run.
//! They are monochrome, so each takes the color of the text around it. The
//! downloads are untrusted: see [`is_safe_svg`].

use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::theme::control;

pub(super) type Logos = std::collections::HashMap<String, std::sync::Arc<[u8]>>;

/// What has been downloaded so far.
pub(super) struct LogoStore(pub Logos);

impl Global for LogoStore {}

/// The provider's logo in a fixed box, so names line up with or without one.
pub(super) fn mark(id: Option<&str>, cx: &gpui_kit::App) -> Div {
    let logo = id.and_then(|id| cx.try_global::<LogoStore>()?.0.get(id));
    div()
        .flex_shrink_0()
        .size(px(control::ICON))
        .children(logo.map(|bytes| Icon::default().data(bytes).size(px(control::ICON))))
}

const MAX_LOGO_BYTES: usize = 64 * 1024;
/// How many logos one download round fetches before the list is updated.
pub(super) const BATCH: usize = 40;

pub(super) fn fetch_all(ids: &[String]) -> Logos {
    let client = match reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .connect_timeout(std::time::Duration::from_secs(10))
        .user_agent("minimal-code")
        .build()
    {
        Ok(client) => client,
        Err(_) => return Logos::new(),
    };

    let ids = &ids[..ids.len().min(1000)];
    if ids.is_empty() {
        return Logos::new();
    }

    let chunk_size = ids.len().div_ceil(8);
    let chunks: Vec<&[String]> = ids.chunks(chunk_size).collect();
    let mut out = Logos::new();

    std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let client = &client;
                scope.spawn(move || {
                    let mut local = Vec::new();
                    for id in chunk {
                        if let Some(bytes) = fetch_one(client, id) {
                            local.push((id.clone(), std::sync::Arc::from(bytes.into_boxed_slice())));
                        }
                    }
                    local
                })
            })
            .collect();

        for handle in handles {
            if let Ok(items) = handle.join() {
                out.extend(items);
            }
        }
    });

    out
}

fn fetch_one(client: &reqwest::blocking::Client, id: &str) -> Option<Vec<u8>> {
    let url = logo_url(id)?;
    let response = client.get(&url).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = read_limited(response)?;
    is_safe_svg(&bytes).then_some(bytes)
}

fn logo_url(id: &str) -> Option<String> {
    let len = id.len();
    if !(1..=80).contains(&len) {
        return None;
    }
    if id.starts_with('.') || id.contains("..") {
        return None;
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_' || b == b'.')
    {
        return None;
    }
    Some(format!("https://models.dev/logos/{id}.svg"))
}

fn read_limited(reader: impl std::io::Read) -> Option<Vec<u8>> {
    use std::io::Read;

    let mut buf = Vec::new();
    reader.take((MAX_LOGO_BYTES as u64) + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > MAX_LOGO_BYTES {
        return None;
    }
    Some(buf)
}

fn is_safe_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = text.trim_start();
    let trimmed = if trimmed.starts_with("<?xml") {
        let Some(end) = trimmed.find("?>") else {
            return false;
        };
        trimmed[end + 2..].trim_start()
    } else {
        trimmed
    };
    if !trimmed.starts_with("<svg") {
        return false;
    }

    let lower = text.to_ascii_lowercase();
    let forbidden = [
        "<!doctype",
        "<!entity",
        "<image",
        "href",
        "<script",
        "<foreignobject",
        "<style",
        "url(http",
        "url(file",
    ];
    !forbidden.iter().any(|pattern| lower.contains(pattern))
}

#[cfg(test)]
mod tests {
    use super::{is_safe_svg, logo_url, read_limited};

    #[test]
    fn logo_url_accepts_valid_ids() {
        assert_eq!(
            logo_url("openai"),
            Some("https://models.dev/logos/openai.svg".to_string())
        );
        assert_eq!(
            logo_url("amazon-bedrock"),
            Some("https://models.dev/logos/amazon-bedrock.svg".to_string())
        );
        assert_eq!(logo_url("x.ai"), Some("https://models.dev/logos/x.ai.svg".to_string()));
    }

    #[test]
    fn logo_url_rejects_invalid_ids() {
        assert_eq!(logo_url(""), None);
        assert_eq!(logo_url("../x"), None);
        assert_eq!(logo_url("a/b"), None);
        assert_eq!(logo_url("A"), None);
        assert_eq!(logo_url("a b"), None);
        assert_eq!(logo_url("a?b"), None);
        assert_eq!(logo_url("a..b"), None);
        assert_eq!(logo_url(".hidden"), None);
        let long = "a".repeat(81);
        assert_eq!(logo_url(&long), None);
    }

    #[test]
    fn is_safe_svg_accepts_valid() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><path fill="currentColor" d="M0 0"/></svg>"#;
        assert!(is_safe_svg(svg));

        let with_xml = br#"<?xml version="1.0" encoding="UTF-8"?><svg xmlns="http://www.w3.org/2000/svg"><path fill="currentColor" d="M0 0"/></svg>"#;
        assert!(is_safe_svg(with_xml));

        let with_url_ref = br#"<svg xmlns="http://www.w3.org/2000/svg"><path fill="url(#a)" d="M0 0"/></svg>"#;
        assert!(is_safe_svg(with_url_ref));
    }

    #[test]
    fn is_safe_svg_rejects_bad() {
        assert!(!is_safe_svg(b"<html><body>nope</body></html>"));
        assert!(!is_safe_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///c:/x.png"/></svg>"#
        ));
        assert!(!is_safe_svg(
            br#"<!DOCTYPE svg><svg xmlns="http://www.w3.org/2000/svg"></svg>"#
        ));
        assert!(!is_safe_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#
        ));
        assert!(!is_safe_svg(&[0xff, 0xfe, 0xfd]));
    }

    #[test]
    fn read_limited_bounds() {
        let data = vec![b'a'; 65_536];
        let got = read_limited(std::io::Cursor::new(data));
        assert_eq!(got.map(|v| v.len()), Some(65_536));

        let data = vec![b'a'; 65_537];
        let got = read_limited(std::io::Cursor::new(data));
        assert!(got.is_none());
    }
}
