//! A small single-line text input with a cursor. The text is zeroized on drop, because the
//! same type holds the master password and form secrets.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zeroize::Zeroize;

#[derive(Default, Clone)]
pub struct Input {
    pub text: String,
    /// Cursor position in characters.
    pub cur: usize,
}

impl Drop for Input {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

impl Input {
    pub fn new(text: &str) -> Input {
        Input { text: text.to_string(), cur: text.chars().count() }
    }

    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn byte(&self, ch: usize) -> usize {
        self.text.char_indices().nth(ch).map(|x| x.0).unwrap_or(self.text.len())
    }

    pub fn insert(&mut self, c: char) {
        let b = self.byte(self.cur);
        self.text.insert(b, c);
        self.cur += 1;
    }

    pub fn set(&mut self, text: &str) {
        self.text.zeroize();
        self.text = text.to_string();
        self.cur = self.len();
    }

    /// Handle an editing key. Returns true when the text changed.
    pub fn key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('u') if ctrl => {
                let had = !self.text.is_empty();
                self.set("");
                had
            }
            KeyCode::Char('w') if ctrl => {
                let end = self.byte(self.cur);
                let head: Vec<char> = self.text[..end].chars().collect();
                let mut i = head.len();
                while i > 0 && head[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && head[i - 1] != ' ' {
                    i -= 1;
                }
                let start = self.byte(i);
                self.text.replace_range(start..end, "");
                let changed = i != self.cur;
                self.cur = i;
                changed
            }
            KeyCode::Char(c) if !ctrl && !k.modifiers.contains(KeyModifiers::ALT) => {
                self.insert(c);
                true
            }
            KeyCode::Backspace if self.cur > 0 => {
                let b = self.byte(self.cur - 1);
                self.text.remove(b);
                self.cur -= 1;
                true
            }
            KeyCode::Delete if self.cur < self.len() => {
                let b = self.byte(self.cur);
                self.text.remove(b);
                true
            }
            KeyCode::Left => {
                self.cur = self.cur.saturating_sub(1);
                false
            }
            KeyCode::Right => {
                self.cur = (self.cur + 1).min(self.len());
                false
            }
            KeyCode::Home => {
                self.cur = 0;
                false
            }
            KeyCode::End => {
                self.cur = self.len();
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    #[test]
    fn edit_with_cursor_and_unicode() {
        let mut i = Input::default();
        for c in "héllo".chars() {
            i.key(k(KeyCode::Char(c)));
        }
        i.key(k(KeyCode::Left));
        i.key(k(KeyCode::Backspace));
        assert_eq!(i.text, "hélo");
        i.key(k(KeyCode::Home));
        i.key(k(KeyCode::Delete));
        assert_eq!(i.text, "élo");
        i.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(i.text, "");
    }
}
