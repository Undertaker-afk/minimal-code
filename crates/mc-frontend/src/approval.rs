//! A local, one-request counterpart of RunApproval's command/cwd check.
//! There is no backend connection or stored approval policy.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decision {
    Allowed,
    Denied,
    Stopped,
}

#[derive(Debug, PartialEq)]
pub struct Approval {
    pub command: String,
    pub working_folder: String,
    decision: Option<Decision>,
}

impl Approval {
    pub fn new(command: &str, working_folder: &str) -> Self {
        Self {
            command: command.into(),
            working_folder: working_folder.into(),
            decision: None,
        }
    }

    pub fn decision(&self) -> Option<Decision> {
        self.decision
    }

    /// The first answer wins, including cancellation by Stop.
    pub fn answer(&mut self, decision: Decision) -> bool {
        if self.decision.is_some() {
            return false;
        }
        self.decision = Some(decision);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Approval, Decision};
    use crate::chat::{Author, Chat, Message};

    #[test]
    fn requests_start_pending_and_only_accept_one_answer_including_stop() {
        for first in [Decision::Allowed, Decision::Denied] {
            let mut request = Approval::new("cargo test", r"D:\Projects\parser");
            assert_eq!(request.decision(), None);
            assert!(request.answer(first));
            for later in [Decision::Allowed, Decision::Denied, Decision::Stopped] {
                assert!(!request.answer(later));
                assert_eq!(request.decision(), Some(first));
            }
        }

        let mut chat = Chat::titled(
            "Approval",
            vec![Message::approval(Approval::new("cargo test", r"D:\Projects\parser"))],
        );
        chat.active_run = Some(0);
        assert!(chat.stop());
        let Author::Approval(request) = &mut chat.messages[0].author else {
            panic!("missing approval")
        };
        assert_eq!(request.decision(), Some(Decision::Stopped));
        assert!(!request.answer(Decision::Allowed));
    }
}
