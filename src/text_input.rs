use winit::{event::Ime, keyboard::KeyCode};

pub struct TextInput {
    text: String,
    cursor: usize,
    limit: usize,
    pub preedit: String,
}

impl TextInput {
    pub fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            limit,
            preedit: String::new(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn parts(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        self.preedit.clear();
        std::mem::take(&mut self.text)
    }

    pub fn insert(&mut self, text: &str) {
        let remaining = self.limit.saturating_sub(self.text.chars().count());
        let accepted: String = text
            .chars()
            .filter(|ch| !ch.is_control())
            .take(remaining)
            .collect();
        self.text.insert_str(self.cursor, &accepted);
        self.cursor += accepted.len();
    }

    pub fn key(&mut self, key: Option<KeyCode>, text: Option<&str>) {
        if !self.preedit.is_empty() {
            return;
        }
        let (left, right) = self.parts();
        let previous = left.char_indices().next_back().map_or(0, |(i, _)| i);
        let next = self.cursor + right.chars().next().map_or(0, char::len_utf8);
        match key {
            Some(KeyCode::ArrowLeft) => self.cursor = previous,
            Some(KeyCode::ArrowRight) => self.cursor = next,
            Some(KeyCode::Home) => self.cursor = 0,
            Some(KeyCode::End) => self.cursor = self.text.len(),
            Some(KeyCode::Backspace) => {
                self.text.drain(previous..self.cursor);
                self.cursor = previous;
            }
            Some(KeyCode::Delete) => {
                self.text.drain(self.cursor..next);
            }
            _ => {
                if let Some(text) = text {
                    self.insert(text);
                }
            }
        }
    }

    pub fn ime(&mut self, event: Ime) {
        match event {
            Ime::Commit(text) => {
                self.preedit.clear();
                self.insert(&text);
            }
            Ime::Preedit(text, _) => self.preedit = text,
            Ime::Disabled => self.preedit.clear(),
            Ime::Enabled => {}
        }
    }
}
