//! Visual modes: characterwise, linewise and block.

use crate::buffer::{Pos, char_width};
use crate::editor::{Cursor, Editor, Mode, RegKind};
use crate::exec::Region;
use crate::insert::{BlockIns, BlockKind};
use crate::parse::{Cmd, Kind, Op, VKind};

/// The current selection, resolved against the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    /// Char range, end exclusive.
    Char(usize, usize),
    Line(usize, usize),
    /// Lines `l1..=l2`, display columns `left..=right`; `eol` extends
    /// every line to its end.
    Block { l1: usize, l2: usize, left: usize, right: usize, eol: bool },
}

/// The size of a selection, so `.` can rebuild it at another cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `cols` is the width minus one on a single line, otherwise the end
    /// column on the last line.
    Char { lines: usize, cols: usize, eol: bool },
    Line { lines: usize },
    Block { lines: usize, width: usize, eol: bool },
}

impl Editor {
    fn vkind(&self) -> VKind {
        match self.mode {
            Mode::Visual(k) => k,
            _ => VKind::Char,
        }
    }

    pub fn selection(&self) -> Sel {
        let b = self.buf();
        let a = self.anchor;
        let c = self.win().cur;
        let (s, e) = if a <= c.pos { (a, c.pos) } else { (c.pos, a) };
        match self.vkind() {
            VKind::Char => {
                let mut end = b.idx(e) + 1;
                if c.want == usize::MAX && e == c.pos {
                    end = b.idx(Pos::new(e.line, b.line_len(e.line))) + 1;
                }
                Sel::Char(b.idx(s), end.min(b.len()))
            }
            VKind::Line => Sel::Line(s.line, e.line),
            VKind::Block => {
                let eol = c.want == usize::MAX;
                let end_of = |p: Pos| {
                    let v = b.vcol(p);
                    if p.col < b.line_len(p.line) { v + char_width(b.ch(b.idx(p)), v) - 1 } else { v }
                };
                let av = b.vcol(a);
                if eol {
                    return Sel::Block { l1: s.line, l2: e.line, left: av.min(b.vcol(c.pos)), right: usize::MAX, eol };
                }
                // The cursor corner follows the wanted column, so the
                // block keeps its width across short lines.
                let (cs, ce) = if b.vcol(c.pos) == c.want { (c.want, end_of(c.pos)) } else { (c.want, c.want) };
                Sel::Block { l1: s.line, l2: e.line, left: av.min(cs), right: end_of(a).max(ce), eol }
            }
        }
    }

    /// Char columns `[c0, c1)` of `line` covered by a block.
    pub fn block_cols(&self, line: usize, left: usize, right: usize, eol: bool) -> (usize, usize) {
        let s = self.buf().line_string(line);
        let len = s.chars().count();
        let (mut c0, mut c1) = (len, len);
        let mut v = 0;
        for (i, ch) in s.chars().enumerate() {
            let w = char_width(ch, v);
            if c0 == len && v + w > left {
                c0 = i;
            }
            if v > right {
                c1 = i;
                break;
            }
            v += w;
        }
        (c0, if eol { len } else { c1.max(c0) })
    }

    /// Columns of `line` to highlight for a selection, and whether the
    /// cell past the end of the line is included.
    pub fn sel_on_line(&self, sel: &Sel, line: usize) -> Option<(usize, usize, bool)> {
        let b = self.buf();
        let len = b.line_len(line);
        match *sel {
            Sel::Char(s, e) => {
                let ls = b.line_start(line);
                if e <= ls || s > ls + len {
                    return None;
                }
                Some((s.saturating_sub(ls), (e - ls).min(len), e > ls + len))
            }
            Sel::Line(l1, l2) => (l1 <= line && line <= l2).then_some((0, len, true)),
            Sel::Block { l1, l2, left, right, eol } => {
                if line < l1 || line > l2 {
                    return None;
                }
                let (c0, c1) = self.block_cols(line, left, right, eol);
                Some((c0, c1, false))
            }
        }
    }

    pub fn shape(&self) -> Shape {
        let b = self.buf();
        let c = self.win().cur;
        let eol = c.want == usize::MAX;
        match self.selection() {
            Sel::Char(s, e) => {
                let (ps, pe) = (b.pos(s), b.pos(e.saturating_sub(1).max(s)));
                let lines = pe.line - ps.line;
                Shape::Char { lines, cols: if lines == 0 { pe.col - ps.col } else { pe.col }, eol }
            }
            Sel::Line(l1, l2) => Shape::Line { lines: l2 - l1 + 1 },
            Sel::Block { l1, l2, left, right, eol } => {
                Shape::Block { lines: l2 - l1 + 1, width: if eol { 1 } else { right - left + 1 }, eol }
            }
        }
    }

    /// Start a selection of the given shape at the cursor.
    pub fn select_shape(&mut self, shape: Shape) {
        let p = self.cur();
        let last = self.buf().last_line();
        self.anchor = p;
        let (kind, pos, want) = match shape {
            Shape::Char { lines, cols, eol } => {
                let pos = if lines == 0 { Pos::new(p.line, p.col + cols) } else { Pos::new((p.line + lines).min(last), cols) };
                (VKind::Char, pos, if eol { Some(usize::MAX) } else { None })
            }
            Shape::Line { lines } => (VKind::Line, Pos::new((p.line + lines - 1).min(last), p.col), None),
            Shape::Block { lines, width, eol } => {
                let line = (p.line + lines - 1).min(last);
                let want = if eol { usize::MAX } else { self.buf().vcol(p) + width - 1 };
                (VKind::Block, Pos::new(line, self.buf().col_at_vcol(line, want)), Some(want))
            }
        };
        self.mode = Mode::Visual(kind);
        self.set_cur(pos);
        if let Some(w) = want {
            self.win_mut().cur.want = w;
        }
    }

    fn leave_visual(&mut self) {
        if let Mode::Visual(k) = self.mode {
            self.last_visual = Some((k, self.anchor, self.win().cur));
            self.mode = Mode::Normal;
        }
    }

    pub fn reselect(&mut self) {
        if let Some((k, anchor, cur)) = self.last_visual {
            self.mode = Mode::Visual(k);
            self.anchor = Pos::new(anchor.line.min(self.buf().last_line()), anchor.col);
            self.win_mut().cur = cur;
            self.clamp();
        }
    }

    /// Line range of the last visual selection, for `'<,'>`.
    pub fn last_visual_lines(&self) -> Option<(usize, usize)> {
        let (_, a, c) = self.last_visual?;
        Some((a.line.min(c.pos.line), a.line.max(c.pos.line)))
    }

    pub fn exec_visual(&mut self, cmd: Cmd) {
        let count = cmd.count;
        let n = count.unwrap_or(1);
        let kind = self.vkind();
        match cmd.kind {
            Kind::Esc => self.leave_visual(),
            Kind::Move(m) => {
                if let Some(t) = self.motion(&m, count, false) {
                    self.apply_target(t);
                }
            }
            Kind::Scroll(_) | Kind::ClearSearch => self.exec_normal(cmd),
            Kind::Visual(k) => {
                if k == kind {
                    self.leave_visual();
                } else {
                    self.mode = Mode::Visual(k);
                }
            }
            Kind::Reselect => {
                let current = (kind, self.anchor, self.win().cur);
                self.reselect();
                self.last_visual = Some(current);
            }
            Kind::VSwap => {
                let c = self.cur();
                let a = self.anchor;
                self.anchor = c;
                self.set_cur(a);
            }
            Kind::VSwapH => {
                if kind != VKind::Block {
                    return self.exec_visual(Cmd { kind: Kind::VSwap, ..cmd });
                }
                let b = self.buf();
                let (a, c) = (self.anchor, self.win().cur);
                let av = b.vcol(a);
                let new_anchor = Pos::new(a.line, b.col_at_vcol(a.line, c.want).min(b.line_len(a.line).saturating_sub(1)));
                let new_cur = Pos::new(c.pos.line, b.col_at_vcol(c.pos.line, av));
                self.anchor = new_anchor;
                self.win_mut().cur = Cursor { pos: new_cur, want: av };
                self.clamp();
            }
            Kind::VSelect(obj, around) => {
                let p = self.cur();
                let Some((start, end, linewise)) = self.buf().text_object(obj, around, p) else { return };
                if end <= start {
                    return;
                }
                if linewise {
                    self.mode = Mode::Visual(VKind::Line);
                }
                self.anchor = self.buf().pos(start);
                let pos = self.buf().pos(end - 1);
                self.set_cur(pos);
            }
            Kind::CmdLine => {
                self.leave_visual();
                self.open_cmdline(':', "'<,'>");
            }
            Kind::VOp(op, upper) => self.visual_op(op, upper, cmd.reg, n),
            Kind::VJoin => {
                let (l1, l2) = self.sel_lines();
                self.leave_visual();
                self.join(l1, l2.max(l1 + 1).min(self.buf().last_line()));
            }
            Kind::VReplace(ch) => {
                let sel = self.selection();
                self.leave_visual();
                for (start, end) in self.sel_spans(&sel).into_iter().rev() {
                    let text: String = self.buf().slice(start, end).chars().map(|c| if c == '\n' { c } else { ch }).collect();
                    self.buf_mut().remove(start, end);
                    self.buf_mut().insert(start, &text);
                }
                let pos = self.sel_start(&sel);
                self.set_cur(pos);
            }
            Kind::VInsert | Kind::VAppend => self.visual_insert(cmd.kind == Kind::VAppend),
            Kind::VPaste => self.visual_paste(cmd.reg),
            _ => {}
        }
    }

    fn sel_lines(&self) -> (usize, usize) {
        let (a, c) = (self.anchor.line, self.cur().line);
        (a.min(c), a.max(c))
    }

    fn sel_start(&self, sel: &Sel) -> Pos {
        match *sel {
            Sel::Char(s, _) => self.buf().pos(s),
            Sel::Line(l1, _) => Pos::new(l1, 0),
            Sel::Block { l1, left, right, eol, .. } => Pos::new(l1, self.block_cols(l1, left, right, eol).0),
        }
    }

    /// The char ranges a selection covers, top to bottom.
    fn sel_spans(&self, sel: &Sel) -> Vec<(usize, usize)> {
        let b = self.buf();
        match *sel {
            Sel::Char(s, e) => vec![(s, e)],
            Sel::Line(l1, l2) => vec![(b.line_start(l1), b.line_start(l2 + 1))],
            Sel::Block { l1, l2, left, right, eol } => (l1..=l2)
                .map(|l| {
                    let (c0, c1) = self.block_cols(l, left, right, eol);
                    (b.line_start(l) + c0, b.line_start(l) + c1)
                })
                .collect(),
        }
    }

    fn visual_op(&mut self, op: Op, upper: bool, reg: Option<char>, amount: usize) {
        let sel = self.selection();
        let (l1, l2) = self.sel_lines();
        self.leave_visual();
        match sel {
            Sel::Block { l1, l2, left, right, eol } if !upper || matches!(op, Op::Delete | Op::Change) => {
                self.block_op(op, l1, l2, left, right, eol || upper, reg, amount);
            }
            Sel::Char(start, end) if !upper => self.apply_op(op, Region { start, end, linewise: false }, reg, amount),
            _ => {
                let region = self.line_region(l1, l2);
                self.apply_op(op, region, reg, amount);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block_op(&mut self, op: Op, l1: usize, l2: usize, left: usize, right: usize, eol: bool, reg: Option<char>, amount: usize) {
        let sel = Sel::Block { l1, l2, left, right, eol };
        let spans = self.sel_spans(&sel);
        let top = self.sel_start(&sel);
        match op {
            Op::Yank | Op::Delete | Op::Change => {
                let rows: Vec<String> = spans.iter().map(|&(s, e)| self.buf().slice(s, e)).collect();
                self.set_reg(reg, rows.join("\n"), RegKind::Block, op != Op::Yank);
                if op == Op::Yank {
                    self.set_cur(top);
                    return;
                }
                // Lines that reach the block are the ones a change types on.
                let reached: Vec<usize> = (l1..=l2)
                    .filter(|&l| self.block_cols(l, left, right, eol).0 < self.buf().line_len(l))
                    .collect();
                for &(s, e) in spans.iter().rev() {
                    self.buf_mut().remove(s, e);
                }
                if op == Op::Change {
                    let lines = reached.into_iter().filter(|&l| l != l1).collect();
                    self.pad_line(l1, left);
                    let origin = Pos::new(l1, self.buf().col_at_vcol(l1, left));
                    self.enter_insert(1, Some(BlockIns { lines, vcol: left, kind: BlockKind::Insert, origin }));
                    self.set_cur(origin);
                } else {
                    self.set_cur(top);
                }
            }
            Op::Indent | Op::Dedent => {
                self.shift_lines(l1, l2, amount, op == Op::Indent);
                let col = self.buf().first_nonblank(l1);
                self.set_cur(Pos::new(l1, col));
            }
            Op::Upper | Op::Lower | Op::ToggleCase => {
                for &(s, e) in spans.iter().rev() {
                    self.case_range(op, s, e);
                }
                self.set_cur(top);
            }
        }
    }

    /// `I` and `A`: type once, repeated on every line of the selection.
    fn visual_insert(&mut self, append: bool) {
        let sel = self.selection();
        self.leave_visual();
        let (lines, vcol, kind, origin) = match sel {
            Sel::Char(s, e) => {
                let idx = if append { (e).min(self.buf().len() - 1) } else { s };
                let pos = self.buf().pos(idx);
                self.enter_insert(1, None);
                self.set_cur(pos);
                return;
            }
            Sel::Line(l1, l2) if append => {
                let origin = Pos::new(l1, self.buf().line_len(l1));
                ((l1 + 1..=l2).collect(), 0, BlockKind::Eol, origin)
            }
            Sel::Line(l1, l2) => {
                let lines = (l1 + 1..=l2).filter(|&l| self.buf().line_len(l) > 0).collect();
                (lines, 0, BlockKind::Insert, Pos::new(l1, 0))
            }
            Sel::Block { l1, l2, eol: true, .. } if append => {
                let origin = Pos::new(l1, self.buf().line_len(l1));
                ((l1 + 1..=l2).collect(), 0, BlockKind::Eol, origin)
            }
            Sel::Block { l1, l2, right, .. } if append => {
                let vcol = right + 1;
                self.pad_line(l1, vcol);
                let origin = Pos::new(l1, self.buf().col_at_vcol(l1, vcol));
                ((l1 + 1..=l2).collect(), vcol, BlockKind::Append, origin)
            }
            Sel::Block { l1, l2, left, right, eol } => {
                let lines = (l1 + 1..=l2)
                    .filter(|&l| self.block_cols(l, left, right, eol).0 < self.buf().line_len(l))
                    .collect();
                self.pad_line(l1, left);
                (lines, left, BlockKind::Insert, Pos::new(l1, self.buf().col_at_vcol(l1, left)))
            }
        };
        self.enter_insert(1, Some(BlockIns { lines, vcol, kind, origin }));
        self.set_cur(origin);
    }

    /// `p` over a selection: the selection is replaced by the register.
    fn visual_paste(&mut self, reg: Option<char>) {
        let Some(r) = self.get_reg(reg) else {
            self.leave_visual();
            return;
        };
        let sel = self.selection();
        let (l1, l2) = self.sel_lines();
        self.leave_visual();
        match sel {
            Sel::Char(start, end) => {
                self.apply_op(Op::Delete, Region { start, end, linewise: false }, None, 1);
                match r.kind {
                    RegKind::Char => self.put_chars(&r.text, start),
                    RegKind::Line => {
                        self.buf_mut().insert(start, "\n");
                        let line = self.buf().pos(start).line + 1;
                        self.put_lines(&r.text, line);
                    }
                    RegKind::Block => {
                        let pos = self.buf().pos(start);
                        let vcol = self.buf().vcol(pos);
                        self.put_block(&r, pos.line, vcol, 1);
                    }
                }
            }
            Sel::Line(..) => {
                let whole = l1 == 0 && l2 == self.buf().last_line();
                let region = self.line_region(l1, l2);
                self.apply_op(Op::Delete, region, None, 1);
                let mut text = r.text.clone();
                if r.kind != RegKind::Line {
                    text.push('\n');
                }
                self.put_lines(&text, l1);
                if whole {
                    // Deleting everything left one empty line behind.
                    let len = self.buf().len();
                    self.buf_mut().remove(len - 1, len);
                }
            }
            Sel::Block { l1, l2, left, right, eol } => {
                self.block_op(Op::Delete, l1, l2, left, right, eol, None, 1);
                match r.kind {
                    RegKind::Line => self.put_lines(&r.text, l2 + 1),
                    _ => self.put_block(&r, l1, left, 1),
                }
            }
        }
    }
}
