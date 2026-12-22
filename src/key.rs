//! Key representation, independent of the terminal library.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Esc,
    Enter,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
}

impl Key {
    /// Keys for a terminal event. Alt+key is how a terminal reports Esc
    /// followed quickly by a key, so it becomes those two keys.
    pub fn from_event(ev: KeyEvent) -> Vec<Key> {
        let mut keys = Vec::new();
        if ev.modifiers.contains(KeyModifiers::ALT) && ev.code != KeyCode::Esc {
            keys.push(Key::Esc);
        }
        keys.extend(Self::single(ev));
        keys
    }

    fn single(ev: KeyEvent) -> Option<Key> {
        if ev.kind == KeyEventKind::Release {
            return None;
        }
        let ctrl = ev.modifiers.contains(KeyModifiers::CONTROL);
        Some(match ev.code {
            KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
                '[' => Key::Esc,
                'h' => Key::Backspace,
                'i' => Key::Tab,
                'm' => Key::Enter,
                // The terminal library reports Ctrl-\ ] ^ _ as Ctrl-4 5 6 7.
                '4' => Key::Ctrl('\\'),
                '5' => Key::Ctrl(']'),
                '6' => Key::Ctrl('^'),
                '7' => Key::Ctrl('_'),
                c => Key::Ctrl(c),
            },
            KeyCode::Char(c) => Key::Char(c),
            KeyCode::Esc => Key::Esc,
            KeyCode::Enter => Key::Enter,
            KeyCode::Tab => Key::Tab,
            KeyCode::BackTab => Key::BackTab,
            KeyCode::Backspace => Key::Backspace,
            KeyCode::Delete => Key::Delete,
            KeyCode::Up => Key::Up,
            KeyCode::Down => Key::Down,
            KeyCode::Left => Key::Left,
            KeyCode::Right => Key::Right,
            KeyCode::Home => Key::Home,
            KeyCode::End => Key::End,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::F(n) => Key::F(n),
            _ => return None,
        })
    }

    /// Short form for the pending-keys display in the status line.
    pub fn show(&self) -> String {
        match self {
            Key::Char(' ') => "␣".into(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
            Key::Esc => "<Esc>".into(),
            Key::Enter => "<CR>".into(),
            Key::Tab => "<Tab>".into(),
            Key::F(n) => format!("<F{n}>"),
            other => format!("<{other:?}>"),
        }
    }
}

/// Parse vim-style key notation (`dw`, `<Esc>`, `<C-v>`, `<CR>`), used by
/// tests and later by configuration.
#[allow(dead_code)]
pub fn parse_keys(s: &str) -> Vec<Key> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<'
            && let Some(end) = chars[i..].iter().position(|&c| c == '>') {
                let name: String = chars[i + 1..i + end].iter().collect();
                if let Some(k) = named(&name) {
                    out.push(k);
                    i += end + 1;
                    continue;
                }
            }
        out.push(Key::Char(chars[i]));
        i += 1;
    }
    out
}

#[allow(dead_code)]
fn named(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "esc" => Key::Esc,
        "cr" | "enter" => Key::Enter,
        "tab" => Key::Tab,
        "bs" => Key::Backspace,
        "del" => Key::Delete,
        "space" => Key::Char(' '),
        "lt" => Key::Char('<'),
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        _ => {
            if let Some(c) = lower.strip_prefix("c-") {
                let mut it = c.chars();
                let ch = it.next()?;
                if it.next().is_some() {
                    return None;
                }
                return Some(Key::Ctrl(ch));
            }
            if let Some(n) = lower.strip_prefix('f') {
                return n.parse().ok().map(Key::F);
            }
            return None;
        }
    })
}
