//! Normal-mode commands and the operators shared with visual mode.

use crate::buffer::{Pos, TAB};
use crate::editor::{Editor, Effect, Mode, RegKind, Register};
use crate::motion::MKind;
use crate::parse::{Cmd, Kind, Motion, Obj, Op, Scroll};

/// A span of text an operator acts on, in rope char indices.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub start: usize,
    pub end: usize,
    pub linewise: bool,
}

fn change_case(op: Op, text: &str) -> String {
    text.chars()
        .flat_map(|c| -> Box<dyn Iterator<Item = char>> {
            match op {
                Op::Upper => Box::new(c.to_uppercase()),
                Op::Lower => Box::new(c.to_lowercase()),
                _ if c.is_uppercase() => Box::new(c.to_lowercase()),
                _ => Box::new(c.to_uppercase()),
            }
        })
        .collect()
}

impl Editor {
    pub fn exec_normal(&mut self, cmd: Cmd) {
        let count = cmd.count;
        let n = count.unwrap_or(1);
        let p = self.cur();
        let len = self.buf().line_len(p.line);
        match cmd.kind {
            Kind::Esc => {}
            Kind::Move(m) => {
                if let Some(t) = self.motion(&m, count, false) {
                    self.apply_target(t);
                }
            }
            Kind::Op(op, obj) => self.operate(op, obj, count, cmd.reg),
            Kind::Insert => self.enter_insert(n, None),
            Kind::Overwrite => {
                self.enter_insert(n, None);
                self.ins.replace = true;
            }
            Kind::Append => {
                self.enter_insert(n, None);
                self.set_cur(Pos::new(p.line, (p.col + 1).min(len)));
            }
            Kind::InsertStart => {
                self.enter_insert(n, None);
                let col = if len == 0 { 0 } else { self.buf().first_nonblank(p.line) };
                self.set_cur(Pos::new(p.line, col));
            }
            Kind::AppendEnd => {
                self.enter_insert(n, None);
                self.set_cur(Pos::new(p.line, len));
            }
            Kind::OpenBelow => self.open_line(true),
            Kind::OpenAbove => self.open_line(false),
            Kind::Paste { before } => self.paste(cmd.reg, before, n),
            Kind::Replace(c) => {
                if p.col + n > len {
                    return;
                }
                let idx = self.buf().idx(p);
                let text: String = std::iter::repeat_n(c, n).collect();
                self.buf_mut().remove(idx, idx + n);
                self.buf_mut().insert(idx, &text);
                self.set_cur(Pos::new(p.line, p.col + n - 1));
            }
            Kind::Join => {
                let last = self.buf().last_line();
                let l2 = (p.line + n.max(2) - 1).min(last);
                self.join(p.line, l2);
            }
            Kind::ToggleCase => {
                let end = (p.col + n).min(len);
                if end > p.col {
                    let idx = self.buf().idx(p);
                    let text = self.buf().slice(idx, idx + end - p.col);
                    let new = change_case(Op::ToggleCase, &text);
                    self.buf_mut().remove(idx, idx + end - p.col);
                    self.buf_mut().insert(idx, &new);
                    self.set_cur(Pos::new(p.line, end));
                }
            }
            Kind::Undo => {
                for _ in 0..n {
                    match self.buf_mut().undo() {
                        Some(pos) => self.set_cur(pos),
                        None => {
                            self.info("Already at oldest change");
                            break;
                        }
                    }
                }
            }
            Kind::Redo => {
                for _ in 0..n {
                    match self.buf_mut().redo() {
                        Some(pos) => self.set_cur(pos),
                        None => {
                            self.info("Already at newest change");
                            break;
                        }
                    }
                }
            }
            Kind::Repeat => self.repeat(count),
            Kind::Visual(kind) => {
                self.anchor = p;
                self.mode = Mode::Visual(kind);
            }
            Kind::Reselect => self.reselect(),
            Kind::CmdLine => self.open_cmdline(':', ""),
            Kind::Search { fwd } => self.open_cmdline(if fwd { '/' } else { '?' }, ""),
            Kind::Scroll(s) => self.do_scroll(s, count),
            Kind::ClearSearch => self.search.hl = false,
            Kind::NextBuf => self.cycle_buffer(true),
            Kind::PrevBuf => self.cycle_buffer(false),
            Kind::GotoBuf(n) => {
                if n <= self.bufs.len() {
                    self.switch_to(n - 1);
                }
            }
            Kind::CloseBuf => self.exec_ex("bd"),
            Kind::ToggleTree => self.toggle_tree(),
            Kind::GrepWord => {
                if let Some((_, word)) = self.buf().word_at(p) {
                    self.open_grep(&format!("\\<{word}\\>"));
                }
            }
            Kind::Hunk(forward) => self.goto_hunk(forward, n),
            Kind::HunkPreview => self.preview_hunk(),
            Kind::Definition => self.lsp_definition(),
            Kind::References => self.lsp_references(),
            Kind::Hover => self.lsp_hover(),
            Kind::RenameAsk => {
                if let Some((_, word)) = self.buf().word_at(p) {
                    self.open_cmdline(':', &format!("rename {word}"));
                }
            }
            Kind::Back => self.go_back(),
            Kind::Diag(forward) => self.diag_jump(forward, n),
            Kind::DiagList => self.diag_list(),
            Kind::Shell => self.open_cmdline('!', ""),
            Kind::ShowOutput => self.show_output(),
            Kind::Rerun => self.save_and_rerun(),
            Kind::Jump(forward) => self.jump(forward),
            Kind::Pick(kind) => self.open_picker(kind),
            Kind::CycleFocus => self.cycle_focus(true),
            Kind::Split(dir) => self.split(dir),
            Kind::Win(k) => self.win_cmd(k),
            Kind::Date => {
                let date = chrono::Local::now().format("%Y-%m-%d").to_string();
                let idx = self.buf().idx(p);
                self.buf_mut().insert(idx, &date);
                self.set_cur(Pos::new(p.line, p.col + date.len() - 1));
            }
            Kind::Suspend => self.effects.push(Effect::Suspend),
            Kind::WriteQuit => self.exec_ex("x"),
            Kind::FileInfo => {
                let b = self.buf();
                let text = format!(
                    "\"{}\"{} {} lines",
                    b.name(),
                    if b.modified() { " [Modified]" } else { "" },
                    b.lines()
                );
                self.info(text);
            }
            _ => {}
        }
    }

    fn open_line(&mut self, below: bool) {
        let p = self.cur();
        let b = self.buf();
        let mut indent = b.indent_of(p.line);
        if b.line_len(p.line) == indent.chars().count() {
            // Whitespace-only line: nothing worth copying.
            indent.clear();
        }
        let pos = if below {
            if crate::insert::opens_block(&b.line_string(p.line), b.path.as_deref()) {
                indent.push_str(b.unit());
            }
            let idx = b.idx(Pos::new(p.line, b.line_len(p.line)));
            self.buf_mut().insert(idx, &format!("\n{indent}"));
            Pos::new(p.line + 1, indent.chars().count())
        } else {
            let idx = b.line_start(p.line);
            self.buf_mut().insert(idx, &format!("{indent}\n"));
            Pos::new(p.line, indent.chars().count())
        };
        self.enter_insert(1, None);
        self.ins.auto_indent = !indent.is_empty();
        self.set_cur(pos);
    }

    /// Run an operator over a motion, text object or line count.
    fn operate(&mut self, op: Op, obj: Obj, count: Option<usize>, reg: Option<char>) {
        let p = self.cur();
        let region = match obj {
            Obj::Lines => {
                let l2 = (p.line + count.unwrap_or(1) - 1).min(self.buf().last_line());
                self.line_region(p.line, l2)
            }
            Obj::Text(t, around) => {
                let Some((start, end, linewise)) = self.buf().text_object(t, around, p) else { return };
                Region { start, end, linewise }
            }
            Obj::Motion(m) => {
                // `cw` on a word changes to the end of that word.
                let m = match m {
                    Motion::WordFwd(big) if op == Op::Change => {
                        let b = self.buf();
                        let on_blank = b.line_len(p.line) == 0 || b.ch(b.idx(p)).is_whitespace();
                        if on_blank { m } else { Motion::WordEndHere(big) }
                    }
                    m => m,
                };
                let Some(t) = self.motion(&m, count, true) else { return };
                self.motion_region(p, t.pos, t.kind)
            }
        };
        self.apply_op(op, region, reg, 1);
    }

    pub fn line_region(&self, l1: usize, l2: usize) -> Region {
        let b = self.buf();
        Region { start: b.line_start(l1), end: b.line_start(l2 + 1), linewise: true }
    }

    fn motion_region(&self, from: Pos, to: Pos, kind: MKind) -> Region {
        let b = self.buf();
        let (a, mut z) = if from <= to { (from, to) } else { (to, from) };
        match kind {
            MKind::Linewise => self.line_region(a.line, z.line),
            MKind::Inclusive => {
                z.col = (z.col + 1).min(b.line_len(z.line));
                Region { start: b.idx(a), end: b.idx(z), linewise: false }
            }
            MKind::Exclusive => {
                // A motion that stops at the start of a later line covers
                // up to the end of the line before, and whole lines if it
                // also began in the indentation.
                if z.col == 0 && z.line > a.line {
                    if a.col <= b.first_nonblank(a.line) && b.line_len(a.line) > 0 || a.col == 0 {
                        return self.line_region(a.line, z.line - 1);
                    }
                    z = Pos::new(z.line - 1, b.line_len(z.line - 1));
                }
                Region { start: b.idx(a), end: b.idx(z), linewise: false }
            }
        }
    }

    /// Apply an operator to a region. `amount` is the number of indent
    /// levels for `>` and `<`.
    pub fn apply_op(&mut self, op: Op, r: Region, reg: Option<char>, amount: usize) {
        let cur = self.cur();
        let (l1, l2) = {
            let b = self.buf();
            let l1 = b.rope.char_to_line(r.start.min(b.len() - 1));
            let l2 = b.rope.char_to_line((r.end.max(r.start + 1) - 1).min(b.len() - 1));
            (l1, l2.max(l1))
        };
        let kind = if r.linewise { RegKind::Line } else { RegKind::Char };
        match op {
            Op::Yank => {
                if r.end > r.start {
                    let text = self.buf().slice(r.start, r.end);
                    self.set_reg(reg, text, kind, false);
                }
                if r.linewise {
                    if l1 < cur.line {
                        self.win_mut().cur.pos.line = l1;
                        self.clamp();
                    }
                } else {
                    let pos = self.buf().pos(r.start);
                    self.set_cur(pos);
                }
            }
            Op::Delete => {
                if r.end <= r.start {
                    return;
                }
                let text = self.buf().slice(r.start, r.end);
                self.set_reg(reg, text, kind, true);
                self.buf_mut().remove(r.start, r.end);
                if r.linewise {
                    let line = l1.min(self.buf().last_line());
                    let col = self.buf().first_nonblank(line);
                    self.set_cur(Pos::new(line, col));
                } else {
                    let pos = self.buf().pos(r.start);
                    self.set_cur(pos);
                }
            }
            Op::Change => {
                if r.linewise {
                    let b = self.buf();
                    let indent = b.indent_of(l1).chars().count().min(b.line_len(l1));
                    let start = b.line_start(l1);
                    let end = b.line_start(l2 + 1) - 1;
                    let text = b.slice(start, end + 1);
                    self.set_reg(reg, text, RegKind::Line, true);
                    self.buf_mut().remove(start + indent, end);
                    self.enter_insert(1, None);
                    self.ins.auto_indent = indent > 0;
                    self.set_cur(Pos::new(l1, indent));
                } else {
                    if r.end > r.start {
                        let text = self.buf().slice(r.start, r.end);
                        self.set_reg(reg, text, RegKind::Char, true);
                        self.buf_mut().remove(r.start, r.end);
                    }
                    self.enter_insert(1, None);
                    let pos = self.buf().pos(r.start);
                    self.set_cur(pos);
                }
            }
            Op::Indent | Op::Dedent => {
                self.shift_lines(l1, l2, amount, op == Op::Indent);
                let col = self.buf().first_nonblank(l1);
                self.set_cur(Pos::new(l1, col));
            }
            Op::Upper | Op::Lower | Op::ToggleCase => {
                self.case_range(op, r.start, r.end);
                if !(r.linewise && l1 == cur.line) {
                    let pos = self.buf().pos(r.start);
                    self.set_cur(pos);
                }
            }
        }
    }

    /// Replace the text of `[start, end)` with a case-changed copy.
    pub fn case_range(&mut self, op: Op, start: usize, end: usize) {
        // Never rewrite the buffer's final newline.
        let end = end.min(self.buf().len() - 1);
        if end <= start {
            return;
        }
        let text = self.buf().slice(start, end);
        let new = change_case(op, &text);
        if new != text {
            self.buf_mut().remove(start, end);
            self.buf_mut().insert(start, &new);
        }
    }

    pub fn shift_lines(&mut self, l1: usize, l2: usize, amount: usize, right: bool) {
        for line in l1..=l2 {
            let start = self.buf().line_start(line);
            if right {
                if self.buf().line_len(line) > 0 {
                    let pad = self.buf().unit().repeat(amount);
                    self.buf_mut().insert(start, &pad);
                }
            } else {
                // Remove up to `amount` levels of leading whitespace.
                let mut width = 0;
                let mut chars = 0;
                for c in self.buf().line_string(line).chars() {
                    let w = match c {
                        ' ' => 1,
                        '\t' => TAB - width % TAB,
                        _ => break,
                    };
                    if width + w > amount * TAB {
                        break;
                    }
                    width += w;
                    chars += 1;
                }
                self.buf_mut().remove(start, start + chars);
            }
        }
    }

    /// Join lines `l1..=l2` into one, as `J` does.
    pub fn join(&mut self, l1: usize, l2: usize) {
        let mut at = None;
        for _ in l1..l2 {
            let b = self.buf();
            let len = b.line_len(l1);
            let nl = b.idx(Pos::new(l1, len));
            let next = b.line_string(l1 + 1);
            let lead = next.chars().take_while(|c| c.is_whitespace()).count();
            let rest = next.chars().nth(lead);
            let ends_blank = len == 0 || b.ch(nl - 1).is_whitespace();
            let space = rest.is_some() && rest != Some(')') && !ends_blank;
            self.buf_mut().remove(nl, nl + 1 + lead);
            if space {
                self.buf_mut().insert(nl, " ");
            }
            at = Some(if space || rest.is_some() { len } else { len.saturating_sub(1) });
        }
        if let Some(col) = at {
            self.set_cur(Pos::new(l1, col));
        }
    }

    // ----- putting text --------------------------------------------------

    fn paste(&mut self, reg: Option<char>, before: bool, n: usize) {
        let Some(r) = self.get_reg(reg) else {
            self.error("Nothing in register");
            return;
        };
        let p = self.cur();
        let b = self.buf();
        let len = b.line_len(p.line);
        match r.kind {
            RegKind::Char => {
                let idx = b.idx(p) + usize::from(!before && len > 0);
                self.put_chars(&r.text.repeat(n), idx);
            }
            RegKind::Line => {
                let line = p.line + usize::from(!before);
                self.put_lines(&r.text.repeat(n), line);
            }
            RegKind::Block => {
                let mut vcol = b.vcol(p);
                if !before && len > 0 {
                    vcol += crate::buffer::char_width(b.ch(b.idx(p)), vcol);
                }
                self.put_block(&r, p.line, vcol, n);
            }
        }
    }

    /// Insert charwise text at a char index and place the cursor as `p`
    /// does.
    pub fn put_chars(&mut self, text: &str, idx: usize) {
        if text.is_empty() {
            return;
        }
        self.buf_mut().insert(idx, text);
        let end = if text.contains('\n') { idx } else { idx + text.chars().count() - 1 };
        let pos = self.buf().pos(end);
        self.set_cur(pos);
    }

    /// Insert whole lines before line `line`.
    pub fn put_lines(&mut self, text: &str, line: usize) {
        let idx = if line >= self.buf().lines() { self.buf().len() } else { self.buf().line_start(line) };
        self.buf_mut().insert(idx, text);
        let col = self.buf().first_nonblank(line);
        self.set_cur(Pos::new(line, col));
    }

    /// Insert a block register with its top-left corner at display column
    /// `vcol` of `line`.
    pub fn put_block(&mut self, r: &Register, line: usize, vcol: usize, n: usize) {
        let rows: Vec<&str> = r.text.split('\n').collect();
        let width_of = |s: &str| s.chars().fold(0, |v, c| v + crate::buffer::char_width(c, v));
        let width = rows.iter().map(|s| width_of(s)).max().unwrap_or(0);
        for (i, row) in rows.iter().enumerate() {
            let l = line + i;
            if l >= self.buf().lines() {
                let end = self.buf().len();
                self.buf_mut().insert(end, "\n");
            }
            self.pad_line(l, vcol);
            let col = self.buf().col_at_vcol(l, vcol);
            let mut text = String::new();
            for _ in 0..n {
                text.push_str(row);
                text.push_str(&" ".repeat(width - width_of(row)));
            }
            if col >= self.buf().line_len(l) {
                text.truncate(text.trim_end_matches(' ').len());
            }
            let idx = self.buf().idx(Pos::new(l, col));
            self.buf_mut().insert(idx, &text);
        }
        let col = self.buf().col_at_vcol(line, vcol);
        self.set_cur(Pos::new(line, col));
    }

    /// Extend a line with spaces so it reaches display column `vcol`.
    pub fn pad_line(&mut self, line: usize, vcol: usize) {
        let b = self.buf();
        let end = Pos::new(line, b.line_len(line));
        let width = b.vcol(end);
        if width < vcol {
            let idx = b.idx(end);
            self.buf_mut().insert(idx, &" ".repeat(vcol - width));
        }
    }

    // ----- scrolling -----------------------------------------------------

    fn do_scroll(&mut self, s: Scroll, count: Option<usize>) {
        let h = (self.win().rect.h as usize).max(1);
        let last = self.buf().last_line();
        let line = self.cur().line;
        let top = self.win().top;
        let want = self.win().cur.want;
        let move_to = |ed: &mut Editor, line: usize| {
            let col = if want == usize::MAX { usize::MAX } else { ed.buf().col_at_vcol(line, want) };
            ed.win_mut().cur.pos = Pos::new(line, col);
            ed.clamp();
        };
        match s {
            Scroll::HalfDown | Scroll::HalfUp => {
                let n = count.unwrap_or(h / 2).max(1);
                if s == Scroll::HalfDown {
                    self.win_mut().top = (top + n).min(last);
                    move_to(self, (line + n).min(last));
                } else {
                    self.win_mut().top = top.saturating_sub(n);
                    move_to(self, line.saturating_sub(n));
                }
            }
            Scroll::PageDown => {
                let new_top = (top + count.unwrap_or(1) * h.saturating_sub(2).max(1)).min(last);
                self.win_mut().top = new_top;
                move_to(self, line.max(new_top));
            }
            Scroll::PageUp => {
                let new_top = top.saturating_sub(count.unwrap_or(1) * h.saturating_sub(2).max(1));
                self.win_mut().top = new_top;
                let bottom = self.bottom_line();
                move_to(self, line.min(bottom));
            }
            Scroll::LineDown => {
                let new_top = (top + count.unwrap_or(1)).min(last);
                self.win_mut().top = new_top;
                move_to(self, line.max(new_top));
            }
            Scroll::LineUp => {
                self.win_mut().top = top.saturating_sub(count.unwrap_or(1));
                let bottom = self.bottom_line();
                move_to(self, line.min(bottom));
            }
            Scroll::Top => self.win_mut().top = line,
            Scroll::Bottom => self.win_mut().top = self.min_top(line, h),
            Scroll::Center => {
                // Walk up until half the window is filled.
                let mut t = line;
                let mut rows = 0;
                while t > 0 {
                    rows += crate::render::rows_of(&self.buf().line_string(t - 1), self.text_width());
                    if rows > h / 2 {
                        break;
                    }
                    t -= 1;
                }
                self.win_mut().top = t;
            }
        }
    }
}
