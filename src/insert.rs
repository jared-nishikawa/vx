//! Insert mode. Everything typed is recorded so it can be replayed for
//! counts (`3ix`), block inserts and `.`.

use crate::buffer::{Pos, TAB};
use crate::editor::{Editor, Mode};
use crate::key::Key;
use std::path::Path;
use std::time::{Duration, Instant};

/// One recorded insert-mode action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ins {
    Key(Key),
    /// Text inserted verbatim (a paste or a register).
    Text(String),
    /// Remove this many chars before the cursor, then insert the text
    /// (a completion taking the place of what was typed).
    Replace(usize, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// Insert at a display column.
    Insert,
    /// Append after a display column, padding short lines.
    Append,
    /// Append at the end of each line.
    Eol,
}

/// The other lines a block insert is repeated on when insert mode ends.
#[derive(Clone, Debug)]
pub struct BlockIns {
    pub lines: Vec<usize>,
    pub vcol: usize,
    pub kind: BlockKind,
    pub origin: Pos,
}

#[derive(Default)]
pub struct InsertSession {
    pub rec: Vec<Ins>,
    pub count: usize,
    pub block: Option<BlockIns>,
    /// When `j` was last typed, for the `jk` escape.
    pub last_j: Option<Instant>,
    /// The current line holds only indentation that vx added itself.
    pub auto_indent: bool,
    pub await_reg: bool,
    /// `R`: typed characters take the place of the ones under the cursor.
    pub replace: bool,
    /// What each typed character replaced (`None` past the end of the
    /// line), so Backspace can put it back.
    pub replaced: Vec<Option<char>>,
}

const JK_TIMEOUT: Duration = Duration::from_millis(1000);

/// Whether a line ends in something that should indent the next line.
pub fn opens_block(line: &str, path: Option<&Path>) -> bool {
    let python = path.and_then(|p| p.extension()).is_some_and(|e| e == "py");
    match line.trim_end().chars().last() {
        Some('{') | Some('(') | Some('[') => true,
        Some(':') => python,
        _ => false,
    }
}

impl Editor {
    pub fn enter_insert(&mut self, count: usize, block: Option<BlockIns>) {
        self.mode = Mode::Insert;
        self.ins = InsertSession { count, block, ..Default::default() };
    }

    pub fn insert_key(&mut self, key: Key) {
        if self.ins.await_reg {
            self.ins.await_reg = false;
            if let Key::Char(c) = key
                && let Some(r) = self.get_reg(Some(c)) {
                    self.insert_text(r.text);
                }
            return;
        }
        if let Key::Ctrl('n') | Key::Ctrl('p') = key {
            return self.complete_key(key == Key::Ctrl('n'));
        }
        // Any other key keeps what completion put in and closes the list.
        self.complete = None;
        match key {
            Key::Esc | Key::Ctrl('c') => self.leave_insert(),
            Key::Ctrl('r') => self.ins.await_reg = true,
            Key::Char('k') if self.jk_pending() => {
                // Take the `j` back out (in replace mode that also puts
                // back what it overwrote).
                if self.ins.replace {
                    self.do_insert(&Ins::Key(Key::Backspace));
                } else {
                    let p = self.cur();
                    let idx = self.buf().idx(p);
                    self.buf_mut().remove(idx - 1, idx);
                    self.win_mut().cur.pos.col -= 1;
                }
                self.ins.rec.pop();
                self.leave_insert();
            }
            _ => {
                let ins = Ins::Key(key);
                if self.do_insert(&ins) {
                    self.ins.rec.push(ins);
                }
                self.ins.last_j = (key == Key::Char('j')).then(Instant::now);
            }
        }
    }

    /// `jk` typed quickly leaves insert mode.
    fn jk_pending(&self) -> bool {
        let recent = self.ins.last_j.is_some_and(|t| t.elapsed() < JK_TIMEOUT);
        let p = self.cur();
        recent
            && self.ins.rec.last() == Some(&Ins::Key(Key::Char('j')))
            && p.col > 0
            && self.buf().ch(self.buf().idx(p) - 1) == 'j'
    }

    /// Insert text verbatim and record it.
    pub fn insert_text(&mut self, text: String) {
        let ins = Ins::Text(text);
        self.do_insert(&ins);
        self.ins.rec.push(ins);
        self.ins.last_j = None;
    }

    /// Perform one insert-mode action at the cursor. Returns false for
    /// keys that do nothing.
    pub fn do_insert(&mut self, ins: &Ins) -> bool {
        let p = self.cur();
        let idx = self.buf().idx(p);
        if self.ins.replace {
            match ins {
                Ins::Key(Key::Char(_)) => {
                    let old = (p.col < self.buf().line_len(p.line)).then(|| self.buf().ch(idx));
                    if old.is_some() {
                        self.buf_mut().remove(idx, idx + 1);
                    }
                    self.ins.replaced.push(old);
                }
                Ins::Key(Key::Backspace) => {
                    // Undo the last overwrite; before the point typing
                    // started, just step left.
                    match self.ins.replaced.pop() {
                        Some(old) => {
                            self.buf_mut().remove(idx - 1, idx);
                            if let Some(c) = old {
                                self.buf_mut().insert(idx - 1, c.encode_utf8(&mut [0; 4]));
                            }
                            self.set_cur(Pos::new(p.line, p.col - 1));
                        }
                        None if p.col > 0 => self.set_cur(Pos::new(p.line, p.col - 1)),
                        None => return false,
                    }
                    return true;
                }
                _ => self.ins.replaced.clear(),
            }
        }
        let key = match ins {
            Ins::Text(text) => {
                self.buf_mut().insert(idx, text);
                let pos = self.buf().pos(idx + text.chars().count());
                self.set_cur(pos);
                self.ins.auto_indent = false;
                return true;
            }
            Ins::Replace(n, text) => {
                let start = idx - (*n).min(p.col);
                self.buf_mut().remove(start, idx);
                self.buf_mut().insert(start, text);
                let pos = self.buf().pos(start + text.chars().count());
                self.set_cur(pos);
                self.ins.auto_indent = false;
                return true;
            }
            Ins::Key(k) => *k,
        };
        match key {
            Key::Char(c) => {
                let mut idx = idx;
                if self.ins.auto_indent && matches!(c, '}' | ')' | ']') {
                    idx -= self.dedent_before_cursor();
                }
                self.buf_mut().insert(idx, c.encode_utf8(&mut [0; 4]));
                let pos = self.buf().pos(idx + 1);
                self.set_cur(pos);
                self.ins.auto_indent = false;
            }
            Key::Enter => self.insert_newline(),
            Key::Tab => {
                let text = if self.buf().expandtab {
                    " ".repeat(TAB - self.buf().vcol(p) % TAB)
                } else {
                    "\t".to_string()
                };
                self.buf_mut().insert(idx, &text);
                self.set_cur(Pos::new(p.line, p.col + text.len()));
                self.ins.auto_indent = false;
            }
            Key::Backspace => {
                if p.col == 0 {
                    if p.line == 0 {
                        return false;
                    }
                    let col = self.buf().line_len(p.line - 1);
                    self.buf_mut().remove(idx - 1, idx);
                    self.set_cur(Pos::new(p.line - 1, col));
                } else {
                    // Spaces back to the previous tab stop go together.
                    let line: Vec<char> = self.buf().line_string(p.line).chars().collect();
                    let stop = (self.buf().vcol(p) - 1) / TAB * TAB;
                    let mut n = 0;
                    let mut v = self.buf().vcol(p);
                    while v > stop && n < p.col && line[p.col - 1 - n] == ' ' {
                        n += 1;
                        v -= 1;
                    }
                    let n = n.max(1);
                    self.buf_mut().remove(idx - n, idx);
                    self.set_cur(Pos::new(p.line, p.col - n));
                }
            }
            Key::Delete => {
                if idx + 1 >= self.buf().len() {
                    return false;
                }
                self.buf_mut().remove(idx, idx + 1);
            }
            Key::Ctrl('w') => {
                if p.col == 0 {
                    return false;
                }
                let start = self.buf().word_back(idx, false).max(self.buf().line_start(p.line));
                self.buf_mut().remove(start, idx);
                self.set_cur(Pos::new(p.line, p.col - (idx - start)));
            }
            Key::Ctrl('u') => {
                if p.col == 0 {
                    return false;
                }
                let indent = self.buf().indent_of(p.line).chars().count();
                let keep = if p.col > indent { indent } else { 0 };
                let start = self.buf().line_start(p.line) + keep;
                self.buf_mut().remove(start, idx);
                self.set_cur(Pos::new(p.line, keep));
            }
            Key::F(3) => {
                let date = chrono::Local::now().format("%Y-%m-%d").to_string();
                self.buf_mut().insert(idx, &date);
                self.set_cur(Pos::new(p.line, p.col + date.len()));
                self.ins.auto_indent = false;
            }
            _ => return false,
        }
        true
    }

    /// Remove one indent level just before the cursor; returns how many
    /// chars went.
    fn dedent_before_cursor(&mut self) -> usize {
        let p = self.cur();
        let line: Vec<char> = self.buf().line_string(p.line).chars().collect();
        if p.col == 0 || !line[..p.col].iter().all(|c| c.is_whitespace()) {
            return 0;
        }
        let n = if line[p.col - 1] == '\t' {
            1
        } else {
            line[..p.col].iter().rev().take(TAB).take_while(|c| **c == ' ').count()
        };
        let idx = self.buf().idx(p);
        self.buf_mut().remove(idx - n, idx);
        n
    }

    fn insert_newline(&mut self) {
        let p = self.cur();
        let b = self.buf();
        let before: String = b.line_string(p.line).chars().take(p.col).collect();
        let mut indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let blank = before.chars().all(|c| c.is_whitespace());
        if opens_block(&before, b.path.as_deref()) {
            indent.push_str(b.unit());
        }
        let mut idx = b.idx(p);
        // Indentation nobody typed after is not left behind.
        if blank && self.ins.auto_indent && p.col > 0 {
            let start = self.buf().line_start(p.line);
            self.buf_mut().remove(start, idx);
            idx = start;
        }
        self.buf_mut().insert(idx, &format!("\n{indent}"));
        self.set_cur(Pos::new(p.line + 1, indent.chars().count()));
        self.ins.auto_indent = !indent.is_empty();
    }

    pub fn leave_insert(&mut self) {
        // Drop indentation that was added automatically and never used.
        if self.ins.auto_indent {
            let p = self.cur();
            let line = self.buf().line_string(p.line);
            if !line.is_empty() && line.chars().all(|c| c.is_whitespace()) {
                let start = self.buf().line_start(p.line);
                self.buf_mut().remove(start, start + line.chars().count());
                self.win_mut().cur.pos.col = 0;
            }
        }
        self.ins.auto_indent = false;
        let rec = std::mem::take(&mut self.ins.rec);
        let count = self.ins.count;
        let block = self.ins.block.take();
        let multiline = rec.iter().any(|r| match r {
            Ins::Key(k) => *k == Key::Enter,
            Ins::Text(t) | Ins::Replace(_, t) => t.contains('\n'),
        });

        for _ in 1..count {
            for r in &rec {
                self.do_insert(r);
            }
        }

        if let Some(bi) = &block
            && !multiline {
                for &line in &bi.lines {
                    if line > self.buf().last_line() {
                        continue;
                    }
                    let col = match bi.kind {
                        BlockKind::Insert => self.buf().col_at_vcol(line, bi.vcol),
                        BlockKind::Append => {
                            self.pad_line(line, bi.vcol);
                            self.buf().col_at_vcol(line, bi.vcol)
                        }
                        BlockKind::Eol => self.buf().line_len(line),
                    };
                    self.win_mut().cur.pos = Pos::new(line, col);
                    for r in &rec {
                        self.do_insert(r);
                    }
                }
            }

        if !self.replaying && self.dot_wants_keys
            && let Some(d) = &mut self.dot {
                d.keys = rec;
            }
        self.dot_wants_keys = false;

        let p = self.cur();
        self.mode = Mode::Normal;
        match block {
            Some(bi) => self.set_cur(bi.origin),
            None => self.set_cur(Pos::new(p.line, p.col.saturating_sub(1))),
        }
    }
}
