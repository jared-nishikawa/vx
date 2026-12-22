//! Editor state and the event dispatcher. The editor never touches the
//! terminal: it consumes `Event`s and exposes state for the renderer, so
//! async jobs and LSP can later feed the same loop.

use crate::buffer::{Buffer, Pos};
use crate::insert::InsertSession;
use crate::key::Key;
use crate::layout::{Node, Rect};
use crate::parse::{self, Cmd, Parsed, VKind};
use crate::render;
use crate::search::Search;
use crate::panel::{Panel, Place};
use crate::lsp::{Complete, LspMsg, Server};
use crate::picker::{GrepMsg, Picker};
use std::sync::mpsc::Sender;
use crate::tree::Tree;
use crate::visual::Shape;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum Event {
    Key(Key),
    Paste(String),
    Resize(u16, u16),
    /// The terminal window got the keyboard back.
    Focus,
    Grep(GrepMsg),
    Lsp(LspMsg),
    /// From the terminal pane's emulator, with the terminal's id.
    Term(u64, alacritty_terminal::event::Event),
}

/// Things the editor asks the terminal front end to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Suspend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual(VKind),
    Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub pos: Pos,
    /// Display column the cursor wants to be in; `usize::MAX` means the
    /// end of the line.
    pub want: usize,
}

pub struct Window {
    pub buf: usize,
    pub cur: Cursor,
    /// First buffer line shown.
    pub top: usize,
    /// Where the text is drawn.
    pub rect: Rect,
    /// Screen row of the window's own name bar, shown when there are
    /// several windows.
    pub label: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegKind {
    Char,
    Line,
    Block,
}

#[derive(Clone, Debug)]
pub struct Register {
    pub text: String,
    pub kind: RegKind,
}

pub struct CmdLine {
    /// `:`, `/` or `?`.
    pub kind: char,
    pub text: String,
    pub hist: Option<usize>,
    /// What was typed before walking the history.
    pub stem: String,
    pub origin: (Cursor, usize),
}

/// The last change, kept for `.`.
#[derive(Clone, Debug)]
pub struct Dot {
    pub cmd: Cmd,
    pub shape: Option<Shape>,
    pub keys: Vec<crate::insert::Ins>,
}

pub struct Editor {
    pub bufs: Vec<Buffer>,
    pub wins: Vec<Window>,
    pub layout: Node,
    /// The focused window. It stays set while the file tree has focus, as
    /// the window that files open in.
    pub focus: usize,
    /// Separator columns between side-by-side panes.
    pub seps: Vec<Rect>,
    pub tree: Option<Tree>,
    pub tree_focus: bool,
    pub tree_rect: Rect,
    /// Asked-for width of the tree; kept while it is closed.
    pub tree_width: u16,
    pub picker: Option<Picker>,
    /// Where background work sends its events; set by the front end.
    pub events: Option<Sender<Event>>,
    /// Numbers background searches, so a stale one's results are dropped.
    pub job_seq: u64,
    /// A text panel (such as a diff preview) shown over everything else.
    pub panel: Option<Panel>,
    /// The terminal pane's shell, which keeps running while hidden.
    pub terminal: Option<crate::term::Terminal>,
    /// The pane is showing and has the keyboard.
    pub term_open: bool,
    pub term_seq: u64,
    /// The jump list: places the last grep or reference search found.
    pub places: Vec<Place>,
    pub place_at: Option<usize>,
    /// Language servers, running or stopped.
    pub lsp: Vec<Server>,
    /// Which server looks after each file; `None` when there is none.
    pub lsp_files: HashMap<PathBuf, Option<usize>>,
    /// Whether servers are started on their own; set by the front end.
    pub lsp_auto: bool,
    /// The completion list, while it is open in insert mode.
    pub complete: Option<Complete>,
    /// Where jumps to a definition came from, for Ctrl-o.
    pub back: Vec<(PathBuf, Pos)>,
    pub mode: Mode,
    pub pending: Vec<Key>,
    pub regs: HashMap<char, Register>,
    pub search: Search,
    /// A `:s///c` waiting for answers.
    pub confirm: Option<crate::cmdline::Confirm>,
    /// Files another program changed, waiting for a load-or-keep answer.
    pub changed: Vec<PathBuf>,
    pub last_find: Option<(char, bool, bool)>,
    pub cmd: Option<CmdLine>,
    pub history: HashMap<char, Vec<String>>,
    /// Message for the status line; the bool marks an error.
    pub msg: Option<(String, bool)>,
    /// Completion candidates shown above the status line.
    pub wild: Option<String>,
    pub ins: InsertSession,
    pub anchor: Pos,
    pub last_visual: Option<(VKind, Pos, Cursor)>,
    pub dot: Option<Dot>,
    pub replaying: bool,
    pub dot_wants_keys: bool,
    pub size: (u16, u16),
    pub quit: bool,
    pub effects: Vec<Effect>,
    pub positions: HashMap<PathBuf, (usize, usize)>,
    pub state_file: Option<PathBuf>,
    /// Where this directory's open files are kept between runs; only
    /// set when vx was started without file arguments.
    pub session_file: Option<PathBuf>,
}

impl Editor {
    pub fn new() -> Self {
        let mut ed = Editor {
            bufs: vec![Buffer::from_text("")],
            wins: vec![Window {
                buf: 0,
                cur: Cursor { pos: Pos::default(), want: 0 },
                top: 0,
                rect: Rect::default(),
                label: None,
            }],
            layout: Node::Leaf(0),
            focus: 0,
            seps: Vec::new(),
            tree: None,
            tree_focus: false,
            tree_rect: Rect::default(),
            tree_width: crate::window::TREE_WIDTH,
            picker: None,
            events: None,
            job_seq: 0,
            panel: None,
            terminal: None,
            term_open: false,
            term_seq: 0,
            places: Vec::new(),
            place_at: None,
            lsp: Vec::new(),
            lsp_files: HashMap::new(),
            lsp_auto: false,
            complete: None,
            back: Vec::new(),
            mode: Mode::Normal,
            pending: Vec::new(),
            regs: HashMap::new(),
            search: Search::default(),
            last_find: None,
            cmd: None,
            history: HashMap::new(),
            confirm: None,
            changed: Vec::new(),
            msg: None,
            wild: None,
            ins: InsertSession::default(),
            anchor: Pos::default(),
            last_visual: None,
            dot: None,
            replaying: false,
            dot_wants_keys: false,
            size: (80, 24),
            quit: false,
            effects: Vec::new(),
            positions: HashMap::new(),
            state_file: None,
            session_file: None,
        };
        ed.resize(80, 24);
        ed
    }

    #[cfg(test)]
    pub fn with_text(text: &str) -> Self {
        let mut ed = Self::new();
        ed.bufs[0] = Buffer::from_text(text);
        ed
    }

    // ----- accessors -----------------------------------------------------

    pub fn win(&self) -> &Window {
        &self.wins[self.focus]
    }

    pub fn win_mut(&mut self) -> &mut Window {
        &mut self.wins[self.focus]
    }

    pub fn buf(&self) -> &Buffer {
        &self.bufs[self.wins[self.focus].buf]
    }

    pub fn buf_mut(&mut self) -> &mut Buffer {
        let b = self.wins[self.focus].buf;
        &mut self.bufs[b]
    }

    pub fn cur(&self) -> Pos {
        self.win().cur.pos
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.msg = Some((text.into(), true));
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.msg = Some((text.into(), false));
    }

    // ----- cursor and view -----------------------------------------------

    /// Keep the cursor on a real position for the current mode.
    pub fn clamp(&mut self) {
        let insert = self.mode == Mode::Insert;
        let b = self.buf();
        let mut p = self.cur();
        p.line = p.line.min(b.last_line());
        let len = b.line_len(p.line);
        p.col = p.col.min(if insert { len } else { len.saturating_sub(1) });
        self.win_mut().cur.pos = p;
    }

    /// Move the cursor and make its column the wanted one.
    pub fn set_cur(&mut self, pos: Pos) {
        self.win_mut().cur.pos = pos;
        self.clamp();
        let p = self.cur();
        let v = self.buf().vcol(p);
        self.win_mut().cur.want = v;
    }

    pub fn text_width(&self) -> usize {
        let w = self.win().rect.w as usize;
        w.saturating_sub(render::gutter_width(self.buf())).max(1)
    }

    fn rows(&self, line: usize) -> usize {
        render::rows_of(&self.buf().line_string(line), self.text_width())
    }

    /// The smallest `top` that still shows `line` in a window `h` rows
    /// high.
    pub fn min_top(&self, line: usize, h: usize) -> usize {
        let mut rows = 0;
        let mut t = line;
        loop {
            rows += self.rows(t);
            if rows > h {
                return if t == line { line } else { t + 1 };
            }
            if t == 0 {
                return 0;
            }
            t -= 1;
        }
    }

    /// Last buffer line fully visible in the focused window.
    pub fn bottom_line(&self) -> usize {
        let h = self.win().rect.h as usize;
        let last = self.buf().last_line();
        let mut line = self.win().top.min(last);
        let mut rows = self.rows(line);
        while line < last {
            rows += self.rows(line + 1);
            if rows > h {
                break;
            }
            line += 1;
        }
        line
    }

    /// Scroll just enough to show the cursor.
    pub fn scroll(&mut self) {
        let line = self.cur().line;
        let h = (self.win().rect.h as usize).max(1);
        let last = self.buf().last_line();
        let mut top = self.win().top.min(last);
        if line < top {
            top = line;
        } else {
            top = top.max(self.min_top(line, h));
        }
        self.win_mut().top = top;
    }

    pub fn resize(&mut self, w: u16, h: u16) {
        self.size = (w, h);
        self.relayout();
        self.term_resize();
    }

    // ----- buffers -------------------------------------------------------

    /// Show buffer `b` in the focused window.
    pub fn switch_to(&mut self, b: usize) {
        if b >= self.bufs.len() || b == self.win().buf {
            return;
        }
        let (cur, top, old) = (self.cur(), self.win().top, self.win().buf);
        self.bufs[old].saved_cursor = cur;
        self.bufs[old].saved_top = top;
        self.win_mut().buf = b;
        self.win_mut().top = self.bufs[b].saved_top;
        let pos = self.bufs[b].saved_cursor;
        self.set_cur(pos);
    }

    /// Open a file in the focused window, reusing its buffer if it is
    /// already loaded.
    pub fn open(&mut self, path: &Path) {
        self.tree_focus = false;
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(i) = self.bufs.iter().position(|b| b.path.as_deref() == Some(abs.as_path())) {
            self.switch_to(i);
            return;
        }
        let (mut buf, new) = match Buffer::open(path) {
            Ok(r) => r,
            Err(e) => {
                self.error(format!("{}: {e}", path.display()));
                return;
            }
        };
        if let Some(&(line, col)) = self.positions.get(&abs) {
            buf.saved_cursor = Pos::new(line.min(buf.last_line()), col);
            buf.saved_top = buf.saved_cursor.line.saturating_sub(self.win().rect.h as usize / 2);
        }
        let text = format!("\"{}\" {}", buf.name(), if new { "[New]".into() } else { format!("{}L", buf.lines()) });
        // An untouched, unnamed buffer is replaced rather than kept around.
        let cur = self.win().buf;
        let scratch = self.bufs[cur].path.is_none() && !self.bufs[cur].modified() && self.bufs[cur].len() == 1;
        if scratch {
            self.bufs[cur] = buf;
            self.win_mut().top = self.bufs[cur].saved_top;
            let pos = self.bufs[cur].saved_cursor;
            self.set_cur(pos);
        } else {
            self.bufs.push(buf);
            self.switch_to(self.bufs.len() - 1);
        }
        self.info(text);
    }

    pub fn cycle_buffer(&mut self, forward: bool) {
        let n = self.bufs.len();
        let cur = self.win().buf;
        self.switch_to(if forward { (cur + 1) % n } else { (cur + n - 1) % n });
    }

    /// Remove buffer `b`, keeping every window on a valid buffer.
    pub fn close_buffer(&mut self, b: usize) {
        self.remember_position(b);
        if self.bufs.len() == 1 {
            self.bufs[0] = Buffer::from_text("");
            for w in &mut self.wins {
                w.top = 0;
                w.cur = Cursor { pos: Pos::default(), want: 0 };
            }
            return;
        }
        // Every window showing it moves to a neighbouring buffer.
        let alt = if b == 0 { 1 } else { b - 1 };
        for w in &mut self.wins {
            if w.buf == b {
                w.buf = alt;
                w.cur = Cursor { pos: self.bufs[alt].saved_cursor, want: 0 };
                w.top = self.bufs[alt].saved_top;
            }
        }
        self.bufs.remove(b);
        for w in &mut self.wins {
            if w.buf > b {
                w.buf -= 1;
            }
        }
    }

    // ----- files changed by other programs -------------------------------

    /// Look at every open file on disk again. One whose text changed is
    /// queued for a load-or-keep answer; nothing is reloaded unasked.
    pub fn check_files(&mut self) {
        for i in 0..self.bufs.len() {
            let b = &mut self.bufs[i];
            let Some(path) = b.path.clone() else { continue };
            let now = crate::buffer::stamp(&path);
            if now == b.disk {
                continue;
            }
            b.disk = now;
            if now.is_none() {
                let name = b.name();
                self.error(format!("\"{name}\" no longer exists on disk; :w writes it back"));
                continue;
            }
            // A new timestamp over the same text is not a change.
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let mut text = String::from_utf8_lossy(&bytes).into_owned();
            if !text.ends_with('\n') {
                text.push('\n');
            }
            if b.rope == text.as_str() {
                b.saved = b.version;
                self.changed.retain(|p| *p != path);
            } else if !self.changed.contains(&path) {
                self.changed.push(path);
            }
        }
    }

    /// Whether keys currently answer the changed-file question. It waits
    /// while something is being typed or the terminal pane has the keys.
    fn asking_about_changes(&self) -> bool {
        !self.changed.is_empty() && self.mode == Mode::Normal && self.pending.is_empty() && !self.term_open && self.picker.is_none()
    }

    /// Put the question for the first waiting file in the status line.
    fn ask_about_changes(&mut self) {
        self.changed.retain(|p| self.bufs.iter().any(|b| b.path.as_ref() == Some(p)));
        if !self.asking_about_changes() {
            return;
        }
        let Some(b) = self.bufs.iter().find(|b| b.path.as_ref() == Some(&self.changed[0])) else { return };
        let name = Path::new(&b.name()).file_name().map_or(b.name(), |n| n.to_string_lossy().into_owned());
        let edits = if b.modified() { " and has unsaved edits" } else { "" };
        self.msg = Some((format!("\"{name}\" changed on disk{edits}: (l)oad it or (k)eep this?"), true));
    }

    fn changed_key(&mut self, k: Key) {
        let load = match k {
            Key::Char('l') => true,
            Key::Char('k') | Key::Esc | Key::Ctrl('c') => false,
            // Anything else leaves the question standing.
            _ => return,
        };
        let path = self.changed.remove(0);
        let Some(i) = self.bufs.iter().position(|b| b.path.as_ref() == Some(&path)) else { return };
        let name = self.bufs[i].name();
        if !load {
            return self.info(format!("Kept the version in the editor of \"{name}\""));
        }
        match std::fs::read(&path) {
            Ok(bytes) => {
                let shown = self.win().buf == i;
                let cursor = if shown { self.cur() } else { self.bufs[i].saved_cursor };
                let b = &mut self.bufs[i];
                b.begin_undo(cursor);
                b.set_text(&String::from_utf8_lossy(&bytes));
                b.saved = b.version;
                b.disk = crate::buffer::stamp(&path);
                b.refresh_base();
                let lines = b.lines();
                self.info(format!("\"{name}\" {lines}L loaded from disk (u undoes it)"));
            }
            Err(e) => self.error(format!("Cannot read {name}: {e}")),
        }
    }

    // ----- cursor positions across sessions ------------------------------

    fn remember_position(&mut self, b: usize) {
        let pos = if self.win().buf == b { self.cur() } else { self.bufs[b].saved_cursor };
        if let Some(path) = self.bufs[b].path.clone() {
            self.positions.insert(path, (pos.line, pos.col));
        }
    }

    pub fn load_state(&mut self, file: Option<PathBuf>) {
        if let Some(f) = &file
            && let Ok(text) = std::fs::read_to_string(f) {
                for line in text.lines() {
                    let mut parts = line.splitn(3, '\t');
                    if let (Some(l), Some(c), Some(p)) = (parts.next(), parts.next(), parts.next())
                        && let (Ok(l), Ok(c)) = (l.parse(), c.parse()) {
                            self.positions.insert(PathBuf::from(p), (l, c));
                        }
                }
            }
        self.state_file = file;
    }

    /// Reopen the files that were open when vx last quit here, and from
    /// now on save them to `file` on quit.
    pub fn load_session(&mut self, file: PathBuf) {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        self.session_file = Some(file);
        let (mut current, mut tree, mut opened) = (None, None, 0);
        for line in text.lines() {
            let mut parts = line.splitn(2, '\t');
            let (Some(kind), Some(rest)) = (parts.next(), parts.next()) else { continue };
            match kind {
                // Files deleted since are left out.
                "file" if Path::new(rest).is_file() => {
                    self.open(Path::new(rest));
                    opened += 1;
                }
                "current" => current = Some(PathBuf::from(rest)),
                "width" => self.tree_width = rest.parse().unwrap_or(self.tree_width),
                "tree" if Path::new(rest).is_dir() => tree = Some(PathBuf::from(rest)),
                _ => {}
            }
        }
        if let Some(i) = current.and_then(|c| self.bufs.iter().position(|b| b.path.as_deref() == Some(c.as_path()))) {
            self.switch_to(i);
        }
        self.msg = None;
        if let Some(root) = tree {
            self.open_tree(root);
            // The files are what was being worked on, not the tree.
            self.tree_focus = opened == 0;
        }
        if opened > 0 {
            self.info(format!("Reopened {opened} file{} from last time", if opened == 1 { "" } else { "s" }));
        }
    }

    fn save_session(&self) {
        let Some(file) = &self.session_file else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut out = format!("width\t{}\n", self.tree_width);
        for path in self.bufs.iter().filter_map(|b| b.path.as_deref()).filter_map(Path::to_str) {
            out.push_str(&format!("file\t{path}\n"));
        }
        if let Some(path) = self.buf().path.as_deref().and_then(Path::to_str) {
            out.push_str(&format!("current\t{path}\n"));
        }
        if let Some(root) = self.tree.as_ref().and_then(|t| t.root.to_str()) {
            out.push_str(&format!("tree\t{root}\n"));
        }
        let _ = std::fs::write(file, out);
    }

    pub fn save_state(&mut self) {
        for b in 0..self.bufs.len() {
            self.remember_position(b);
        }
        self.save_session();
        let Some(file) = &self.state_file else { return };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut out = String::new();
        for (path, (line, col)) in self.positions.iter().take(2000) {
            if let Some(p) = path.to_str() {
                out.push_str(&format!("{line}\t{col}\t{p}\n"));
            }
        }
        let _ = std::fs::write(file, out);
    }

    // ----- registers -----------------------------------------------------

    pub fn get_reg(&self, name: Option<char>) -> Option<Register> {
        self.regs.get(&name.unwrap_or('"').to_ascii_lowercase()).cloned()
    }

    pub fn set_reg(&mut self, name: Option<char>, text: String, kind: RegKind, delete: bool) {
        match name {
            Some('_') => return,
            Some(c) if c.is_ascii_uppercase() => {
                let lower = c.to_ascii_lowercase();
                let mut reg = self.regs.remove(&lower).unwrap_or(Register { text: String::new(), kind });
                if kind == RegKind::Line && reg.kind != RegKind::Line {
                    if !reg.text.is_empty() {
                        reg.text.push('\n');
                    }
                    reg.kind = RegKind::Line;
                }
                reg.text.push_str(&text);
                self.regs.insert('"', reg.clone());
                self.regs.insert(lower, reg);
                return;
            }
            Some(c) => {
                self.regs.insert(c, Register { text: text.clone(), kind });
            }
            None if !delete => {
                self.regs.insert('0', Register { text: text.clone(), kind });
            }
            None if text.contains('\n') => {
                for n in (1..9u8).rev() {
                    if let Some(r) = self.regs.remove(&((b'0' + n) as char)) {
                        self.regs.insert((b'0' + n + 1) as char, r);
                    }
                }
                self.regs.insert('1', Register { text: text.clone(), kind });
            }
            None => {
                self.regs.insert('-', Register { text: text.clone(), kind });
            }
        }
        self.regs.insert('"', Register { text, kind });
    }

    // ----- events --------------------------------------------------------

    pub fn handle(&mut self, ev: Event) {
        match ev {
            Event::Resize(w, h) => self.resize(w, h),
            Event::Focus => self.check_files(),
            Event::Key(k) => self.key(k),
            Event::Paste(s) => self.pasted(s),
            Event::Grep(msg) => self.grep_event(msg),
            Event::Lsp(msg) => self.lsp_event(msg),
            // Nothing in the editor proper changes; skip the housekeeping.
            Event::Term(id, ev) => return self.term_event(id, ev),
        }
        self.settle();
    }

    #[cfg(test)]
    pub fn feed(&mut self, keys: &str) {
        for k in crate::key::parse_keys(keys) {
            self.handle(Event::Key(k));
        }
    }

    fn key(&mut self, k: Key) {
        let cur = self.cur();
        self.buf_mut().begin_undo(cur);
        self.msg = None;
        if self.term_open {
            return self.term_key(k);
        }
        if self.confirm.is_some() {
            return self.confirm_key(k);
        }
        if self.asking_about_changes() {
            return self.changed_key(k);
        }
        if self.picker.is_some() {
            return self.picker_key(k);
        }
        if self.panel.is_some() && self.overlay_key(k) {
            return;
        }
        if self.tree_focus && self.mode == Mode::Normal && self.tree.is_some() {
            return self.tree_key(k);
        }
        match self.mode {
            Mode::Insert => self.insert_key(k),
            Mode::Command => self.cmdline_key(k),
            Mode::Normal | Mode::Visual(_) => self.normal_key(k),
        }
    }

    /// After every event: close finished undo groups and fix up the view.
    fn settle(&mut self) {
        if self.mode != Mode::Insert && self.pending.is_empty() && self.confirm.is_none() {
            for b in &mut self.bufs {
                b.end_undo();
            }
        }
        self.clamp();
        self.scroll();
        // Other windows may show a buffer that just got shorter.
        let focus = self.focus;
        for (i, w) in self.wins.iter_mut().enumerate() {
            if i != focus {
                let b = &self.bufs[w.buf];
                w.cur.pos.line = w.cur.pos.line.min(b.last_line());
                w.cur.pos.col = w.cur.pos.col.min(b.line_len(w.cur.pos.line).saturating_sub(1));
                w.top = w.top.min(b.last_line());
            }
        }
        for i in 0..self.wins.len() {
            let b = self.wins[i].buf;
            self.bufs[b].update_hunks();
            self.bufs[b].update_syntax();
        }
        if self.mode != Mode::Insert {
            self.complete = None;
        }
        self.ask_about_changes();
        self.lsp_sync();
        let rows = self.tree_rect.h as usize;
        if let Some(t) = &mut self.tree {
            t.scroll(rows);
        }
    }

    fn normal_key(&mut self, k: Key) {
        self.pending.push(k);
        let visual = matches!(self.mode, Mode::Visual(_));
        match parse::parse(&self.pending, visual) {
            Parsed::More => {}
            Parsed::Bad => self.pending.clear(),
            Parsed::Done(cmd) => {
                self.pending.clear();
                let change = cmd.kind.is_change();
                let shape = if visual && change { Some(self.shape()) } else { None };
                let before = self.buf().version;
                if visual {
                    self.exec_visual(cmd);
                } else {
                    self.exec_normal(cmd);
                }
                let inserting = self.mode == Mode::Insert;
                if change && (inserting || self.buf().version != before) {
                    self.dot = Some(Dot { cmd, shape, keys: Vec::new() });
                    self.dot_wants_keys = inserting;
                }
            }
        }
    }

    /// Bracketed paste: text arrives whole instead of as keystrokes.
    fn pasted(&mut self, text: String) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.term_open {
            return self.term_paste(&text);
        }
        if self.picker.is_some() {
            return self.picker_paste(&text);
        }
        match self.mode {
            Mode::Insert => self.insert_text(text),
            Mode::Command => {
                if let Some(c) = &mut self.cmd {
                    c.text.push_str(text.lines().next().unwrap_or(""));
                }
                self.cmdline_changed();
            }
            Mode::Normal => {
                let cur = self.cur();
                self.buf_mut().begin_undo(cur);
                let idx = self.buf().idx(cur);
                self.buf_mut().insert(idx, &text);
                let end = self.buf().pos(idx + text.chars().count().saturating_sub(1));
                self.set_cur(end);
            }
            Mode::Visual(_) => {}
        }
    }

    /// `.`: run the last change again.
    pub fn repeat(&mut self, count: Option<usize>) {
        let Some(mut dot) = self.dot.clone() else { return };
        if count.is_some() {
            dot.cmd.count = count;
            if let Some(d) = &mut self.dot {
                d.cmd.count = count;
            }
        }
        self.replaying = true;
        match dot.shape {
            Some(shape) => {
                self.select_shape(shape);
                self.exec_visual(dot.cmd);
            }
            None => self.exec_normal(dot.cmd),
        }
        if self.mode == Mode::Insert {
            for ins in &dot.keys {
                self.do_insert(ins);
            }
            self.ins.rec = dot.keys;
            self.leave_insert();
        }
        self.replaying = false;
    }
}
