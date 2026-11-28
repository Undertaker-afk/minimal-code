use crate::{
    icons,
    state::{Phase, TuiState},
    theme,
};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph, Wrap},
};

pub(crate) fn ui(f: &mut Frame<'_>, state: &mut TuiState) {
    if f.area().width < 24 || f.area().height < 10 {
        f.render_widget(Paragraph::new("Enlarge the terminal to continue."), f.area());
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(4),
            Constraint::Length(1),
        ])
        .split(f.area());

    let header = Paragraph::new(Line::from(vec![
        Span::styled(
            format!("{} minimal code", icons::BRAND),
            Style::default().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(&state.model, Style::default().fg(theme::TEXT)),
        Span::raw("  "),
        Span::styled(
            if state.plan_mode { "Plan" } else { "Build" },
            Style::default().fg(theme::ACCENT),
        ),
        Span::raw("  "),
        Span::styled(format!("turn {}", state.turn), Style::default().fg(theme::MUTED)),
        Span::raw("  "),
        Span::styled(&state.status, Style::default().fg(theme::MUTED)),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::BORDER)),
    );
    f.render_widget(header, chunks[0]);

    let wide = f.area().width >= 80;
    let body = if wide {
        Layout::horizontal([Constraint::Percentage(68), Constraint::Percentage(32)]).split(chunks[1])
    } else {
        Layout::vertical([Constraint::Min(1), Constraint::Length(3)]).split(chunks[1])
    };

    let display = if state.show_summary && !state.summary.is_empty() {
        format!("{}\n\nReasoning summary\n{}", state.output, state.summary)
    } else {
        state.output.clone()
    };
    let output_text = Text::from(display);
    let columns = usize::from(body[0].width.saturating_sub(2)).max(1);
    let rows: usize = output_text
        .lines
        .iter()
        .map(|line| line.width().div_ceil(columns).max(1))
        .sum();
    let bottom = rows.saturating_sub(usize::from(body[0].height.saturating_sub(2)));
    let bottom = u16::try_from(bottom).unwrap_or(u16::MAX);
    state.scroll = if state.follow_output {
        bottom
    } else {
        state.scroll.min(bottom)
    };
    let output = Paragraph::new(output_text)
        .wrap(Wrap { trim: false })
        .scroll((state.scroll, 0))
        .block(Block::default().borders(Borders::ALL).title("Conversation"));
    f.render_widget(output, body[0]);
    if !state.suggestions.is_empty() {
        let area = body[0];
        let height = (state.suggestions.len() as u16 + 2).min(area.height);
        let menu = ratatui::layout::Rect::new(area.x, area.bottom() - height, area.width, height);
        let rows = state
            .suggestions
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let style = if index == state.selected {
                    Style::default().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme::TEXT)
                };
                Line::styled(option.as_str(), style)
            })
            .collect::<Vec<_>>();
        f.render_widget(ratatui::widgets::Clear, menu);
        f.render_widget(
            Paragraph::new(rows).block(Block::bordered().title("Tab to insert")),
            menu,
        );
    }

    let mut tool_lines: Vec<Line> = state
        .tools
        .iter()
        .rev()
        .take(usize::from(body[1].height.saturating_sub(3)).min(12))
        .rev()
        .map(|t| {
            let mut spans = vec![Span::styled(format!("{} {} ", t.marker(), t.name), t.style())];
            if !t.detail.is_empty() {
                spans.push(Span::styled(t.detail.clone(), Style::default().fg(theme::MUTED)));
            }
            Line::from(spans)
        })
        .collect();
    if tool_lines.is_empty() {
        tool_lines.push(Line::from(Span::styled(
            "No tool activity yet.",
            Style::default().fg(theme::MUTED),
        )));
    }
    let usage_line = format!(
        "in {}  cache r/w {}/{}  out {}  think {}{}",
        state.usage.input,
        state.usage.cache_read,
        state.usage.cache_write,
        state.usage.output,
        state.usage.reasoning,
        state.usd.map(|u| format!("  ${u:.4}")).unwrap_or_default()
    );
    tool_lines.push(Line::from(Span::styled(usage_line, Style::default().fg(theme::ACCENT))));
    let side = Paragraph::new(Text::from(tool_lines))
        .wrap(Wrap { trim: true })
        .block(Block::default().borders(Borders::ALL).title("Tools / Usage"));
    f.render_widget(side, body[1]);

    let prompt_title = match state.phase {
        Phase::Running => "Steer",
        Phase::Idle | Phase::Done => icons::PROMPT,
    };
    let prompt = Paragraph::new(state.input.as_str())
        .wrap(Wrap { trim: false })
        .block(Block::default().borders(Borders::ALL).title(prompt_title));
    f.render_widget(prompt, chunks[2]);
    let x = chunks[2].x + 1 + cursor_x_offset(&state.input, state.cursor, chunks[2].width.saturating_sub(2));
    let y = chunks[2].y + 1;
    f.set_cursor_position((x.min(chunks[2].x + chunks[2].width.saturating_sub(2)), y));

    let help = Paragraph::new(Line::from(vec![
        Span::styled("Enter", Style::default().fg(theme::ACCENT)),
        Span::raw(" send/steer  "),
        Span::styled("Ctrl+C", Style::default().fg(theme::ACCENT)),
        Span::raw(" cancel/quit  "),
        Span::styled("Ctrl+L", Style::default().fg(theme::ACCENT)),
        Span::raw(" clear  "),
        Span::styled("PgUp/PgDn", Style::default().fg(theme::ACCENT)),
        Span::raw(" scroll"),
    ]));
    f.render_widget(help, chunks[3]);
}

fn cursor_x_offset(input: &str, cursor: usize, max_width: u16) -> u16 {
    let width = input.chars().take(cursor).count() as u16;
    width.min(max_width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn following_output_keeps_the_latest_line_visible() {
        let mut terminal = Terminal::new(TestBackend::new(72, 24)).unwrap();
        let mut state = TuiState::new("test-model".into());
        state.output = "previous line\n".repeat(40) + "latest response";
        terminal.draw(|frame| ui(frame, &mut state)).unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("latest response"));
    }
}
