use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::text_input::TextInput;

const HISTORY_LIMIT: usize = 64;
const INPUT_LIMIT: usize = 240;
const RECENT_DURATION: Duration = Duration::from_secs(9);

pub struct Message {
    pub text: String,
    pub system: bool,
}

pub struct Chat {
    messages: VecDeque<Message>,
    pub draft: TextInput,
    pub scroll: usize,
    pub recent_until: Option<Instant>,
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            messages: VecDeque::new(),
            draft: TextInput::new(INPUT_LIMIT),
            scroll: 0,
            recent_until: None,
        }
    }
}

impl Chat {
    pub fn open(&mut self, initial: &str) {
        self.draft.take();
        self.draft.insert(initial);
        self.scroll = 0;
    }

    pub fn push(&mut self, text: impl Into<String>, system: bool, now: Instant) {
        if self.messages.len() == HISTORY_LIMIT {
            self.messages.pop_front();
        }
        self.messages.push_back(Message {
            text: text.into(),
            system,
        });
        self.scroll = 0;
        self.recent_until = Some(now + RECENT_DURATION);
    }

    pub fn messages(&self) -> &VecDeque<Message> {
        &self.messages
    }

    pub fn recent(&self, now: Instant) -> bool {
        self.recent_until.is_some_and(|until| now < until)
    }

    pub fn scroll(&mut self, rows: i32) {
        self.scroll = self
            .scroll
            .saturating_add_signed(rows as isize)
            .min(self.messages.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn chat_edits_utf8_at_the_cursor_and_keeps_control_characters_out() {
        let mut chat = Chat::default();
        chat.open("/");
        chat.draft.insert("привет");
        chat.draft.key(Some(KeyCode::ArrowLeft), None);
        chat.draft.key(Some(KeyCode::Backspace), None);
        chat.draft.insert("е\n");
        assert_eq!(chat.draft.take(), "/привет");
    }
}
