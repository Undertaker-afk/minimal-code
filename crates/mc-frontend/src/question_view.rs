//! The agent's questions (`ask`). The run waits for the answer, so a pending
//! request always has a card. A request's questions are answered one by one:
//! with an option button, or by typing in the input field.

use gpui_kit::component::{Icon, IconName, button::Button};
use gpui_kit::*;

use crate::App;
use crate::chat::{Chat, ChatId};
use crate::theme::{Palette, control, palette, radius, space, text};
use mc_runtime::{QuestionId, QuestionPrompt};

/// What the input field or an option button did with an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// It is not one of the offered options.
    NotAnOption,
    /// Kept; the request has more questions.
    Next,
    /// The last one: these go to the session.
    Complete(QuestionId, Vec<String>),
}

impl Chat {
    pub fn pending_question(&self) -> Option<&QuestionPrompt> {
        self.view.questions.iter().find(|prompt| prompt.outcome.is_none())
    }

    fn restore_answers(&mut self, id: QuestionId, answers: Vec<String>) {
        let mut answers = answers;
        answers.pop();
        if !answers.is_empty() {
            self.answers = Some((id, answers));
        }
    }

    /// How many questions of `request` have an answer already.
    fn answered(&self, request: QuestionId) -> usize {
        match &self.answers {
            Some((id, answers)) if *id == request => answers.len(),
            _ => 0,
        }
    }

    /// Takes the answer to the open question; `None` without one.
    pub fn take_answer(&mut self, answer: &str) -> Option<Answer> {
        let prompt = self.pending_question()?;
        let id = prompt.id;
        let total = prompt.questions.len();
        let question = prompt.questions.get(self.answered(id))?;
        if !question.options.is_empty() && !question.options.iter().any(|option| option == answer) {
            return Some(Answer::NotAnOption);
        }
        let mut answers = match self.answers.take() {
            Some((kept, answers)) if kept == id => answers,
            _ => Vec::new(),
        };
        answers.push(answer.to_owned());
        if answers.len() == total {
            return Some(Answer::Complete(id, answers));
        }
        self.answers = Some((id, answers));
        Some(Answer::Next)
    }
}

impl App {
    /// Returns whether the answer was taken, so the input field can be cleared.
    pub(crate) fn answer_question(&mut self, chat_id: ChatId, answer: &str, cx: &mut Context<Self>) -> bool {
        let Some(chat) = self.chats.get_mut(chat_id) else {
            return false;
        };
        let taken = match chat.take_answer(answer) {
            None | Some(Answer::NotAnOption) => false,
            Some(Answer::Next) => true,
            Some(Answer::Complete(id, answers)) => {
                match chat.session.as_ref().map(|s| s.answer_question(id, answers.clone())) {
                    Some(Err(error)) => {
                        let message = format!("The answer was not accepted: {error}");
                        chat.restore_answers(id, answers);
                        self.session_notice(chat_id, &message, cx);
                        false
                    }
                    _ => true,
                }
            }
        };
        cx.notify();
        taken
    }

    pub(crate) fn question_card(&self, chat: &Chat, prompt: &QuestionPrompt, cx: &mut Context<Self>) -> Div {
        let colors: &Palette = palette(cx);
        let chat_id = chat.id();
        let total = prompt.questions.len();
        let index = chat.answered(prompt.id).min(total.saturating_sub(1));
        let title = if total > 1 {
            format!("The agent has a question ({} of {total})", index + 1)
        } else {
            "The agent has a question".to_owned()
        };
        let question = prompt.questions.get(index);
        let options = question.map_or(&[][..], |question| question.options.as_slice());
        let buttons = options.iter().enumerate().map(|(number, option)| {
            let answer = option.clone();
            Button::new(SharedString::from(format!(
                "answer-{chat_id:?}-{}-{index}-{number}",
                prompt.id
            )))
            .outline()
            .w_full()
            .h(px(control::ROW))
            .label(option.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.answer_question(chat_id, &answer, cx);
            }))
        });
        crate::slop::glass(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S3))
                .p(px(space::S4))
                .border_1()
                .border_color(colors.border_strong)
                .rounded(px(radius::MD))
                .text_size(px(text::SM)),
            cx,
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2))
                .font_weight(FontWeight::SEMIBOLD)
                .child(Icon::new(IconName::CircleAlert).size(px(control::ICON)))
                .child(title),
        )
        .child(
            div()
                .min_w_0()
                .child(question.map(|q| q.text.clone()).unwrap_or_default()),
        )
        .children(buttons)
        .child(div().text_color(colors.text_muted).child(if options.is_empty() {
            "Type your answer below and press Enter."
        } else {
            "Choose an answer, or press Stop to end the run."
        }))
    }
}

#[cfg(test)]
mod tests {
    use crate::chat::Chat;
    use mc_runtime::QuestionId;

    #[test]
    fn restore_answers_keeps_earlier_answers() {
        let mut chat = Chat::titled("t");
        let id = QuestionId(1);
        chat.restore_answers(id, vec!["a".to_owned(), "b".to_owned()]);
        assert_eq!(chat.answers, Some((id, vec!["a".to_owned()])));
    }
}
