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

/// Only what logos need is allowed, nothing else. A list of forbidden things
/// has been bypassed again and again (OWASP ASVS 5.2.7; DOMPurify and others keep
/// allowlists), so every element and attribute outside these lists makes the
/// whole logo unusable. The renderer shows the static subset only, but it can
/// load local files through `<image>` and `href`, which are not on the lists.
const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "defs",
    "clippath",
    "mask",
    "lineargradient",
    "radialgradient",
    "stop",
    "title",
    "desc",
];

const ATTRIBUTES: &[&str] = &[
    "d",
    "fill",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "clip-path",
    "clippathunits",
    "mask",
    "maskunits",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "transform",
    "viewbox",
    "width",
    "height",
    "x",
    "y",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x1",
    "y1",
    "x2",
    "y2",
    "fx",
    "fy",
    "points",
    "id",
    "class",
    "shape-rendering",
    "role",
    "aria-label",
    "aria-hidden",
    "preserveaspectratio",
    "version",
    "xmlns",
    "xmlns:xlink",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientunits",
    "gradienttransform",
];

fn is_safe_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut rest = text.trim_start();
    if let Some(after) = rest.strip_prefix("<?xml") {
        let Some(end) = after.find("?>") else {
            return false;
        };
        rest = after[end + 2..].trim_start();
    }
    if !rest.starts_with("<svg") {
        return false;
    }
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return false;
            };
            rest = &after[end + 3..];
            continue;
        }
        // A doctype, an entity or CDATA section, or another instruction.
        if rest.starts_with("<!") || rest.starts_with("<?") {
            return false;
        }
        let Some((tag, after)) = split_tag(rest) else {
            return false;
        };
        if !tag_is_allowed(tag) {
            return false;
        }
        rest = after;
    }
    true
}

/// The text inside `<...>` and what follows it. A `>` inside quotes does not end the tag.
fn split_tag(text: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    for (index, letter) in text.char_indices().skip(1) {
        match (quote, letter) {
            (None, '"' | '\'') => quote = Some(letter),
            (Some(open), _) if open == letter => quote = None,
            (None, '>') => return Some((&text[1..index], &text[index + 1..])),
            _ => {}
        }
    }
    None
}

fn tag_is_allowed(tag: &str) -> bool {
    let tag = tag.trim().trim_end_matches('/').trim_end();
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(name) => (true, name.trim_start()),
        None => (false, tag),
    };
    let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
    if !ELEMENTS.contains(&tag[..name_end].to_ascii_lowercase().as_str()) {
        return false;
    }
    let attributes = &tag[name_end..];
    if closing {
        attributes.trim().is_empty()
    } else {
        attributes_are_allowed(attributes)
    }
}

/// Every attribute is on the list and quoted. Values may point only inside the file.
fn attributes_are_allowed(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        if text.is_empty() {
            return true;
        }
        let Some((name, after)) = text.split_once('=') else {
            return false;
        };
        let name = name.trim().to_ascii_lowercase();
        if !ATTRIBUTES.contains(&name.as_str()) {
            return false;
        }
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|letter| matches!(letter, '"' | '\'')) else {
            return false;
        };
        let Some(end) = after[1..].find(quote) else {
            return false;
        };
        if !value_stays_inside(&after[1..=end]) {
            return false;
        }
        text = &after[end + 2..];
    }
}

fn value_stays_inside(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    if value.contains("javascript:") || value.contains("data:") {
        return false;
    }
    // `url(#id)` is a reference inside the file; any other address is not.
    value
        .split("url(")
        .skip(1)
        .all(|after| after.trim_start().starts_with('#'))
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
    fn only_listed_elements_and_attributes_pass() {
        let wrap =
            |inner: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{inner}</svg>"#);
        // What logos use.
        assert!(is_safe_svg(
            wrap(r#"<g transform="scale(2)"><path d="M0 0" fill-rule="evenodd"/><circle cx="1" cy="1" r="2"/></g>"#)
                .as_bytes()
        ));
        assert!(is_safe_svg(wrap(r#"<defs><clipPath id="a"><rect width="1" height="1"/></clipPath></defs><path clip-path="url(#a)" d="M0 0"/>"#).as_bytes()));
        assert!(is_safe_svg(
            wrap(r#"<title>Name</title><!-- a comment --><path d="M0 0" aria-label="a > b"/>"#).as_bytes()
        ));
        // Event handlers, in any case or place.
        assert!(!is_safe_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg" onload="x()"></svg>"#
        ));
        assert!(!is_safe_svg(
            wrap(r#"<g ONCLICK="x()"><path d="M0 0"/></g>"#).as_bytes()
        ));
        assert!(!is_safe_svg(wrap(r#"<svg onload="x()"></svg>"#).as_bytes()));
        // Elements that can run, load or restyle things.
        for inner in [
            r#"<foreignObject><div/></foreignObject>"#,
            r##"<use href="#a"/>"##,
            r#"<image href="a.png"/>"#,
            r#"<a href="x"><path d="M0 0"/></a>"#,
            r#"<animate attributeName="x"/>"#,
            r#"<set attributeName="x"/>"#,
            r#"<style>*{fill:red}</style>"#,
            r#"<![CDATA[x]]>"#,
        ] {
            assert!(!is_safe_svg(wrap(inner).as_bytes()), "{inner}");
        }
        // Attributes: style, addresses, unquoted or valueless ones.
        for inner in [
            r#"<path d="M0 0" style="fill:red"/>"#,
            r#"<path d="M0 0" xlink:href="a.png"/>"#,
            r#"<path d="M0 0" fill=red/>"#,
            r#"<path d="M0 0" disabled/>"#,
            r#"<path d="M0 0" fill="url(data:image/png;base64,AA)"/>"#,
            r#"<path d="M0 0" fill="url(//evil.example/x)"/>"#,
            r#"<path d="M0 0" fill="url(https://evil.example/x)"/>"#,
            r#"<path d="M0 0" fill="javascript:alert(1)"/>"#,
        ] {
            assert!(!is_safe_svg(wrap(inner).as_bytes()), "{inner}");
        }
        // A tag that never closes, or a quote that never ends.
        assert!(!is_safe_svg(b"<svg><path d=\"M0 0"));
        assert!(!is_safe_svg(b"<svg><path d=\"M0 0\""));
    }

    /// Every logo of the public catalog, as the app would load it. Needs the
    /// network: `cargo test -p mc-frontend real_logos -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn real_logos_mostly_pass_the_filter() {
        let providers = super::super::catalog::fetch().expect("catalog");
        let ids: Vec<String> = providers.iter().map(|provider| provider.id.clone()).collect();
        let found = super::fetch_all(&ids);
        let missing: Vec<_> = ids.iter().filter(|id| !found.contains_key(*id)).collect();
        println!("{} of {} logos accepted; left out: {missing:?}", found.len(), ids.len());
        assert!(found.len() * 100 >= ids.len() * 90, "the filter is too strict");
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
