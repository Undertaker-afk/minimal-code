use crate::state::{Phase, TuiState};
use crossterm::event::{KeyCode, KeyModifiers};

pub(crate) fn handle_key(key: crossterm::event::KeyEvent, state: &mut TuiState, handle: &mc_agent::AgentHandle) {
    match (key.modifiers, key.code) {
        (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
            if state.phase == Phase::Running {
                handle.cancel();
                state.status = "Cancelling...".to_owned();
            } else {
                state.should_quit = true;
            }
        }
        (KeyModifiers::CONTROL, KeyCode::Char('l')) => {
            state.output.clear();
            state.tools.clear();
            state.scroll = 0;
        }
        (_, KeyCode::Enter) => {
            if let Some(text) = state.take_input() {
                if state.phase == Phase::Running {
                    if handle.steer(text.clone()) {
                        state.push_line(&format!("[steer queued] {text}"));
                    } else {
                        state.push_line("[cannot steer: agent not running]");
                    }
                }
            }
        }
        (_, KeyCode::Backspace) => state.backspace(),
        (_, KeyCode::Delete) => state.delete(),
        (_, KeyCode::Left) => state.move_left(),
        (_, KeyCode::Right) => state.move_right(),
        (_, KeyCode::Up) => {
            state.follow_output = false;
            state.scroll = state.scroll.saturating_sub(1);
        }
        (_, KeyCode::Down) => {
            state.scroll = state.scroll.saturating_add(1);
        }
        (_, KeyCode::PageUp) => {
            state.follow_output = false;
            state.scroll = state.scroll.saturating_sub(10);
        }
        (_, KeyCode::PageDown) => {
            state.scroll = state.scroll.saturating_add(10);
        }
        (_, KeyCode::End) => {
            state.follow_output = true;
            state.scroll = u16::MAX;
        }
        (_, KeyCode::Home) => {
            state.follow_output = false;
            state.scroll = 0;
        }
        (KeyModifiers::NONE | KeyModifiers::SHIFT, KeyCode::Char(c)) => {
            state.insert_char(c);
        }
        _ => {}
    }
}
