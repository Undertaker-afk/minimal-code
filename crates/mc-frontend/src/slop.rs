//! The "AI Slop" theme: the look of a typical AI-generated website, on purpose.
//! A parody beside Dark and Light. Everything here leaves those two untouched:
//! each helper returns its input unchanged unless AI Slop is chosen.

use gpui_kit::component::button::Button;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, ai};

/// A translucent "glass" card: soft corners, a thin light edge, a violet shadow.
pub fn glass(card: Div, cx: &gpui_kit::App) -> Div {
    card.when(theme::is_slop(cx), |card| {
        card.rounded(px(ai::CARD_RADIUS))
            .bg(ai::WHITE.opacity(ai::GLASS_OPACITY))
            .border_1()
            .border_color(ai::WHITE.opacity(ai::EDGE_OPACITY))
            .shadow(vec![soft_shadow(ai::VIOLET, 12., 36., 0.28)])
    })
}

fn soft_shadow(color: Hsla, y: f32, blur: f32, opacity: f32) -> BoxShadow {
    BoxShadow {
        color: color.opacity(opacity),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The violet-to-blue gradient of main buttons and large action areas.
pub fn gradient() -> Background {
    linear_gradient(90., linear_color_stop(ai::VIOLET, 0.), linear_color_stop(ai::BLUE, 1.))
}

/// Fills a main button with the gradient.
pub fn accent(button: Button, cx: &gpui_kit::App) -> Button {
    if theme::is_slop(cx) {
        button
            .bg(gradient())
            .text_color(ai::WHITE)
            .border_color(ai::WHITE.opacity(ai::EDGE_OPACITY))
    } else {
        button
    }
}

/// Buttons that lead somewhere get the obligatory arrow.
pub fn arrow(label: &'static str, cx: &gpui_kit::App) -> SharedString {
    if theme::is_slop(cx) {
        format!("{label} →").into()
    } else {
        label.into()
    }
}

/// The soft violet light behind the top of the page. GPUI has no radial
/// gradient, so a wide blurred shadow of a thin strip stands in for it.
pub fn glow(cx: &gpui_kit::App) -> Option<Div> {
    theme::is_slop(cx).then(|| {
        div()
            .absolute()
            .top(px(-ai::GLOW_HEIGHT))
            .left(relative(0.25))
            .w(relative(0.5))
            .h(px(ai::GLOW_HEIGHT))
            .rounded_full()
            .shadow(vec![BoxShadow {
                color: ai::VIOLET.opacity(0.55),
                offset: point(px(0.), px(0.)),
                blur_radius: px(ai::GLOW_BLUR),
                spread_radius: px(ai::GLOW_SPREAD),
                inset: false,
            }])
    })
}

fn mix(from: Hsla, to: Hsla, at: f32) -> Hsla {
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let channel = |from: f32, to: f32| from + (to - from) * at;
    Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: 1.,
    }
    .into()
}

/// One color per letter, from light violet to light blue: GPUI cannot fill
/// text with a gradient.
fn gradient_runs(text: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let last = text.chars().count().saturating_sub(1).max(1) as f32;
    text.char_indices()
        .enumerate()
        .map(|(index, (start, letter))| {
            let color = mix(ai::LIGHT_VIOLET, ai::LIGHT_BLUE, index as f32 / last);
            (start..start + letter.len_utf8(), HighlightStyle::color(color))
        })
        .collect()
}

/// A heading in white whose last `words` words carry the gradient.
pub fn headline(text: &'static str, words: usize) -> StyledText {
    let start = tail_start(text, words);
    let runs = gradient_runs(&text[start..])
        .into_iter()
        .map(|(range, style)| (range.start + start..range.end + start, style));
    StyledText::new(text).with_highlights(runs)
}

/// Where the last `words` words of `text` begin.
fn tail_start(text: &str, words: usize) -> usize {
    let spaces: Vec<_> = text.match_indices(' ').map(|(index, _)| index + 1).collect();
    match spaces.len().checked_sub(words) {
        Some(index) => spaces.get(index).copied().unwrap_or(text.len()),
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{gradient_runs, tail_start};

    #[test]
    fn every_letter_of_a_gradient_text_gets_its_own_run_on_character_borders() {
        let text = "on? ✨";
        let runs = gradient_runs(text);
        assert_eq!(runs.len(), text.chars().count());
        assert!(runs.iter().all(|(range, _)| text.get(range.clone()).is_some()));
        assert_ne!(runs.first().unwrap().1.color, runs.last().unwrap().1.color);
    }

    #[test]
    fn only_the_last_words_of_a_heading_get_the_gradient() {
        let text = "What should we work on?";
        assert_eq!(&text[tail_start(text, 2)..], "work on?");
        assert_eq!(&text[tail_start(text, 1)..], "on?");
        assert_eq!(tail_start(text, 9), 0);
        assert_eq!(&text[tail_start(text, 0)..], "");
    }
}
