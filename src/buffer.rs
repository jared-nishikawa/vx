//! A text buffer: a rope plus file metadata and undo history.
//!
//! Invariant: the rope is never empty and always ends with a newline, so
//! every line (including the last) is terminated and `lines()` is
//! `len_lines() - 1`.

use crate::git::Hunk;
use crate::syntax::Syntax;
use ropey::Rope;
use std::fs;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthChar;

pub const TAB: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    /// Char index within the line.
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Self {
        Pos { line, col }
    }
}

/// Display width of a char that starts at display column `vcol`.
pub fn char_width(c: char, vcol: usize) -> usize {
    match c {
        '\t' => TAB - vcol % TAB,
        c if (c as u32) < 0x20 || c as u32 == 0x7f => 2,
        c => c.width().unwrap_or(1).max(1),
    }
}

#[derive(Clone)]
struct Snapshot {
    rope: Rope,
    cursor: Pos,
    version: u64,
}

pub struct Buffer {
    pub rope: Rope,
    pub path: Option<PathBuf>,
    /// Identifies the current text state; restored by undo and redo.
    pub version: u64,
    pub saved: u64,
    counter: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    open: Option<Snapshot>,
    first_edit: Option<usize>,
    pub expandtab: bool,
    /// Cursor and scroll position kept while the buffer is not displayed.
    pub saved_cursor: Pos,
    pub saved_top: usize,
    /// The file's text in git's index, if it is tracked.
    pub base: Option<String>,
    /// Where the buffer differs from `base`.
    pub hunks: Vec<Hunk>,
    /// The version `hunks` was computed for.
    pub hunks_for: Option<u64>,
    /// Parse tree for highlighting, when the language is known.
    pub syntax: Option<Syntax>,
    /// The file's modification time and size when it was last read or
    /// written, to notice another program changing it.
    pub disk: Option<Stamp>,
}

pub type Stamp = (std::time::SystemTime, u64);

/// A file's modification time and size, if it exists.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn wants_tabs(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(name, "Makefile" | "makefile" | "GNUmakefile") || matches!(ext, "go" | "mk")
}

fn pos_in(rope: &Rope, idx: usize) -> Pos {
    let idx = idx.min(rope.len_chars().saturating_sub(1));
    let line = rope.char_to_line(idx);
    Pos::new(line, idx - rope.line_to_char(line))
}

impl Buffer {
    pub fn from_text(text: &str) -> Self {
        let mut rope = Rope::from_str(text);
        let n = rope.len_chars();
        if n == 0 || rope.char(n - 1) != '\n' {
            rope.insert_char(n, '\n');
        }
        Buffer {
            rope,
            path: None,
            version: 0,
            saved: 0,
            counter: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            open: None,
            first_edit: None,
            expandtab: true,
            saved_cursor: Pos::default(),
            saved_top: 0,
            base: None,
            hunks: Vec::new(),
            hunks_for: None,
            syntax: None,
            disk: None,
        }
    }

    /// Open a file. A path that does not exist yet gives an empty buffer;
    /// the bool says whether that happened.
    pub fn open(path: &Path) -> io::Result<(Self, bool)> {
        let abs = std::path::absolute(path)?;
        let (mut buf, new) = match fs::read(&abs) {
            Ok(bytes) => (Self::from_text(&String::from_utf8_lossy(&bytes)), false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::from_text(""), true),
            Err(e) => return Err(e),
        };
        buf.expandtab = !wants_tabs(&abs);
        buf.disk = stamp(&abs);
        buf.path = Some(abs);
        buf.refresh_base();
        buf.detect_syntax();
        Ok((buf, new))
    }

    /// Write to `path`, or to the buffer's own file. Returns the path
    /// written and the line count.
    pub fn save(&mut self, path: Option<&Path>) -> io::Result<(PathBuf, usize)> {
        let target = match path {
            Some(p) => std::path::absolute(p)?,
            None => self
                .path
                .clone()
                .ok_or_else(|| io::Error::other("No file name"))?,
        };
        let file = fs::File::create(&target)?;
        self.rope.write_to(BufWriter::new(file))?;
        if self.path.is_none() {
            self.expandtab = !wants_tabs(&target);
            self.path = Some(target.clone());
            self.detect_syntax();
        }
        if self.path.as_deref() == Some(target.as_path()) {
            self.saved = self.version;
            self.disk = stamp(&target);
        }
        Ok((target, self.lines()))
    }

    pub fn modified(&self) -> bool {
        self.version != self.saved
    }

    /// Name for display: relative to the working directory when possible.
    pub fn name(&self) -> String {
        match &self.path {
            None => "[No Name]".into(),
            Some(p) => {
                let rel = std::env::current_dir()
                    .ok()
                    .and_then(|cwd| p.strip_prefix(&cwd).ok().map(|r| r.to_path_buf()));
                rel.unwrap_or_else(|| p.clone()).display().to_string()
            }
        }
    }

    // ----- reading -------------------------------------------------------

    pub fn len(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn lines(&self) -> usize {
        self.rope.len_lines() - 1
    }

    pub fn last_line(&self) -> usize {
        self.lines() - 1
    }

    /// Chars in the line, not counting its newline.
    pub fn line_len(&self, line: usize) -> usize {
        self.rope.line(line).len_chars() - 1
    }

    pub fn line_string(&self, line: usize) -> String {
        let l = self.rope.line(line);
        l.slice(..l.len_chars() - 1).to_string()
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line)
    }

    pub fn idx(&self, p: Pos) -> usize {
        self.rope.line_to_char(p.line) + p.col
    }

    pub fn pos(&self, idx: usize) -> Pos {
        pos_in(&self.rope, idx)
    }

    pub fn ch(&self, idx: usize) -> char {
        self.rope.char(idx)
    }

    pub fn slice(&self, start: usize, end: usize) -> String {
        self.rope.slice(start..end).to_string()
    }

    /// Display column where the char at `p` starts.
    pub fn vcol(&self, p: Pos) -> usize {
        let mut v = 0;
        for c in self.rope.line(p.line).chars().take(p.col) {
            if c == '\n' {
                break;
            }
            v += char_width(c, v);
        }
        v
    }

    /// Char index of the cell at display column `vcol`, or the line length
    /// when the line does not reach that far.
    pub fn col_at_vcol(&self, line: usize, vcol: usize) -> usize {
        let mut v = 0;
        for (i, c) in self.rope.line(line).chars().enumerate() {
            if c == '\n' {
                return i;
            }
            v += char_width(c, v);
            if v > vcol {
                return i;
            }
        }
        self.line_len(line)
    }

    pub fn first_nonblank(&self, line: usize) -> usize {
        let len = self.line_len(line);
        self.rope
            .line(line)
            .chars()
            .take(len)
            .position(|c| !c.is_whitespace())
            .unwrap_or(len.saturating_sub(1))
    }

    /// Leading whitespace of a line.
    pub fn indent_of(&self, line: usize) -> String {
        self.rope
            .line(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    /// One level of indentation for this buffer.
    pub fn unit(&self) -> &'static str {
        if self.expandtab { "    " } else { "\t" }
    }

    // ----- editing -------------------------------------------------------

    fn touch(&mut self, idx: usize) {
        self.counter += 1;
        self.version = self.counter;
        self.first_edit = Some(self.first_edit.map_or(idx, |f| f.min(idx)));
    }

    pub fn insert(&mut self, idx: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        self.touch(idx);
        self.rope.insert(idx, text);
    }

    pub fn remove(&mut self, start: usize, end: usize) {
        let end = end.min(self.len());
        if end <= start {
            return;
        }
        self.touch(start);
        self.rope.remove(start..end);
        let n = self.rope.len_chars();
        if n == 0 || self.rope.char(n - 1) != '\n' {
            self.rope.insert_char(n, '\n');
        }
    }

    /// Make the text `new`, touching only the part that differs so the
    /// change undoes like any other edit.
    pub fn set_text(&mut self, new: &str) {
        let mut new = new.to_string();
        if !new.ends_with('\n') {
            new.push('\n');
        }
        let old: Vec<char> = self.rope.chars().collect();
        let new: Vec<char> = new.chars().collect();
        let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let room = old.len().min(new.len()) - head;
        let tail = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        let middle: String = new[head..new.len() - tail].iter().collect();
        self.insert(head, &middle);
        let at = head + middle.chars().count();
        self.remove(at, at + old.len() - tail - head);
    }

    // ----- undo ----------------------------------------------------------

    /// Start an undo group unless one is already open.
    pub fn begin_undo(&mut self, cursor: Pos) {
        if self.open.is_none() {
            self.first_edit = None;
            self.open = Some(Snapshot { rope: self.rope.clone(), cursor, version: self.version });
        }
    }

    /// Close the open undo group, keeping it only if the text changed.
    pub fn end_undo(&mut self) {
        if let Some(mut snap) = self.open.take()
            && snap.version != self.version {
                if let Some(i) = self.first_edit {
                    snap.cursor = pos_in(&snap.rope, i);
                }
                self.undo.push(snap);
                self.redo.clear();
            }
        self.first_edit = None;
    }

    pub fn undo(&mut self) -> Option<Pos> {
        self.open = None;
        let snap = self.undo.pop()?;
        self.redo.push(Snapshot {
            rope: self.rope.clone(),
            cursor: snap.cursor,
            version: self.version,
        });
        self.rope = snap.rope;
        self.version = snap.version;
        Some(snap.cursor)
    }

    pub fn redo(&mut self) -> Option<Pos> {
        self.open = None;
        let snap = self.redo.pop()?;
        self.undo.push(Snapshot {
            rope: self.rope.clone(),
            cursor: snap.cursor,
            version: self.version,
        });
        self.rope = snap.rope;
        self.version = snap.version;
        Some(snap.cursor)
    }
}
