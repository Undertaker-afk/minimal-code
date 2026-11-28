//! The status panel above the input field in a chat: workspace, session,
//! context use, rate limits and the last turn.

use std::time::Duration;

use gpui_kit::component::{Icon, IconName, Sizable};
use gpui_kit::*;

use crate::theme::{color, radius, space, text};

/// What the AI provider reports. There is no AI connected yet, so only mock
/// chats have this; otherwise the panel shows "–" instead of made-up numbers.
#[derive(Clone)]
pub struct Usage {
    pub context_used: u32,
    pub context_max: u32,
    pub five_hour: f32,
    pub five_hour_reset: Duration,
    pub weekly: f32,
    pub weekly_reset: Duration,
    pub cost_usd: f32,
    pub model: &'static str,
    pub cache_hit: f32,
    pub last_turn: Duration,
}

pub struct Status<'a> {
    pub workspace: &'a str,
    pub session: Duration,
    pub prompts: usize,
    pub usage: Option<&'a Usage>,
}

/// "51m", "3h 0m", "20s".
pub fn duration(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    }
}

/// "84k", "1M".
fn tokens(n: u32) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{}M", n / 1_000_000),
    }
}

/// The home folder shortened to "~".
pub fn short_path(path: &str) -> String {
    match std::env::var("USERPROFILE") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

const DASH: &str = "–";

/// A thin bar from 0 to 1. Without a value only the track is drawn.
fn meter(share: Option<f32>) -> Div {
    let track = div()
        .w(px(72.))
        .h(px(space::S1))
        .rounded(px(radius::FULL))
        .bg(color::BORDER);
    match share {
        Some(share) => track.child(
            div()
                .h_full()
                .w(relative(share.clamp(0., 1.)))
                .rounded(px(radius::FULL))
                .bg(color::TEXT),
        ),
        None => track,
    }
}

/// Label, bar, percentage and an optional detail, e.g. "↻ 50m".
fn gauge(label: &'static str, share: Option<f32>, detail: Option<String>) -> Div {
    let percent = share.map_or(DASH.to_string(), |s| format!("{:.0}%", s * 100.));
    div()
        .flex()
        .items_center()
        .gap(px(space::S2))
        .child(div().text_color(color::TEXT_MUTED).child(label))
        .child(meter(share))
        .child(div().min_w(px(space::S8)).child(percent))
        .children(detail.map(|d| div().text_color(color::TEXT_MUTED).child(d)))
}

pub fn panel(status: Status) -> impl IntoElement {
    let usage = status.usage;
    let prompts = match status.prompts {
        1 => "1 Prompt".to_string(),
        n => format!("{n} Prompts"),
    };
    let cost = usage.map_or(DASH.to_string(), |u| format!("${:.2}", u.cost_usd));

    let header = div()
        .flex()
        .items_center()
        .gap(px(space::S2))
        .child(Icon::new(IconName::Folder).xsmall().text_color(color::TEXT_MUTED))
        .child(div().flex_1().min_w_0().truncate().child(short_path(status.workspace)))
        .child(
            div()
                .flex_shrink_0()
                .text_color(color::TEXT_MUTED)
                .child(format!("Sitzung {} · {prompts} · {cost}", duration(status.session))),
        );

    let context = usage.map(|u| u.context_used as f32 / u.context_max.max(1) as f32);
    let gauges = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(space::S6))
        .gap_y(px(space::S1))
        .child(gauge(
            "Kontext",
            context,
            usage.map(|u| format!("{} / {}", tokens(u.context_used), tokens(u.context_max))),
        ))
        .child(gauge(
            "5 Std.",
            usage.map(|u| u.five_hour),
            usage.map(|u| format!("↻ {}", duration(u.five_hour_reset))),
        ))
        .child(gauge(
            "Woche",
            usage.map(|u| u.weekly),
            usage.map(|u| format!("↻ {}", duration(u.weekly_reset))),
        ));

    let last_turn = usage.map(|u| {
        div().text_color(color::TEXT_MUTED).child(format!(
            "Letzter Zug {} mit {} · Cache {:.0}%",
            duration(u.last_turn),
            u.model,
            u.cache_hit * 100.
        ))
    });

    div()
        .flex()
        .flex_col()
        .gap(px(space::S2))
        .px(px(space::S4))
        .py(px(space::S3))
        .text_size(px(text::XS))
        .text_color(color::TEXT)
        .bg(color::RAISED)
        .border_1()
        .border_color(color::BORDER)
        .rounded(px(radius::MD))
        .child(header)
        .child(gauges)
        .children(last_turn)
}

#[cfg(test)]
mod tests {
    use super::{duration, tokens};
    use std::time::Duration;

    #[test]
    fn numbers_are_short() {
        assert_eq!(duration(Duration::from_secs(20)), "20s");
        assert_eq!(duration(Duration::from_secs(51 * 60 + 5)), "51m");
        assert_eq!(duration(Duration::from_secs(3 * 3600)), "3h 0m");
        assert_eq!(tokens(84_000), "84k");
        assert_eq!(tokens(1_000_000), "1M");
        assert_eq!(tokens(512), "512");
    }
}
