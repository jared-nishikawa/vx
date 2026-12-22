//! Text panels and the jump list. A panel is a block of read-only text
//! shown over the bottom of the screen, such as a diff preview or hover
//! text; the jump list is the set of places the last grep or reference
//! search found.

use crate::buffer::Pos;
use crate::editor::Editor;
use crate::key::Key;
use std::path::PathBuf;

/// A block of text shown over the bottom of the screen.
pub struct Panel {
    pub title: String,
    pub lines: Vec<String>,
    /// Lines scrolled up from the end.
    pub scroll: usize,
    /// Colour the lines as a diff.
    pub diff: bool,
}

/// A location in a file, with the text that goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    /// Zero-based.
    pub line: usize,
    pub col: usize,
    pub text: String,
}

impl Editor {
    /// Rows a panel's text area can use.
    pub fn overlay_rows(&self) -> usize {
        (self.size.1 as usize).saturating_sub(2) * 7 / 10
    }

    /// A key while a text panel is up. Returns false when the key should
    /// go on to the editor after closing it.
    pub fn overlay_key(&mut self, k: Key) -> bool {
        let page = self.overlay_rows().max(2);
        let Some(p) = &mut self.panel else { return false };
        let (scroll, max) = (&mut p.scroll, p.lines.len().saturating_sub(1));
        match k {
            Key::Char('k') | Key::Ctrl('y') | Key::Up => *scroll = (*scroll + 1).min(max),
            Key::Char('j') | Key::Ctrl('e') | Key::Down => *scroll = scroll.saturating_sub(1),
            Key::Ctrl('u') => *scroll = (*scroll + page / 2).min(max),
            Key::Ctrl('d') => *scroll = scroll.saturating_sub(page / 2),
            Key::Ctrl('b') | Key::PageUp => *scroll = (*scroll + page - 1).min(max),
            Key::Ctrl('f') | Key::PageDown => *scroll = scroll.saturating_sub(page - 1),
            Key::Char('g') => *scroll = max,
            Key::Char('G') => *scroll = 0,
            _ => {
                self.panel = None;
                // `:` closes the panel and starts a command in one go.
                return k != Key::Char(':');
            }
        }
        true
    }

    /// `<leader>j` and `<leader>k`: go to the next or previous place in
    /// the jump list (the last grep's matches or the last references).
    pub fn jump(&mut self, forward: bool) {
        let n = self.places.len();
        if n == 0 {
            return self.error("No places to jump to (a grep or `gr` fills the list)");
        }
        let i = match (self.place_at, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) if i + 1 < n => i + 1,
            (Some(i), false) if i > 0 => i - 1,
            _ => return self.error(if forward { "No more places after this one" } else { "No places before this one" }),
        };
        let place = self.places[i].clone();
        self.open(&place.path);
        if self.buf().path.as_deref() != Some(place.path.as_path()) {
            return;
        }
        self.place_at = Some(i);
        self.set_cur(Pos::new(place.line, place.col));
        self.info(format!("[{}/{n}] {}", i + 1, place.text));
    }
}
