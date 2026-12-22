//! Drawing. The editor is rendered into a grid of styled cells; the
//! terminal front end then writes out only the rows that changed.

use crate::buffer::{Buffer, Pos, char_width};
use crate::editor::{Editor, Mode, Window};
use crate::parse::VKind;
use crate::panel::Panel;
use crate::lsp::Complete;
use crate::picker::{PickKind, Picker};
use crate::tree::Tree;

/// Red, green, blue.
pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Style {
    /// ANSI 256-colour indices; `None` is the terminal default.
    pub fg: Option<u8>,
    pub bg: Option<u8>,
    pub bold: bool,
    /// Exact colours (foreground, background) that take the place of
    /// the indices; only the terminal pane has them.
    pub rgb: (Option<Rgb>, Option<Rgb>),
    pub underline: bool,
}

impl Style {
    const fn fg(c: u8) -> Style {
        Style { fg: Some(c), bg: None, bold: false, rgb: (None, None), underline: false }
    }
    const fn on(fg: u8, bg: u8) -> Style {
        Style { fg: Some(fg), bg: Some(bg), bold: false, rgb: (None, None), underline: false }
    }
    const fn bold(mut self) -> Style {
        self.bold = true;
        self
    }
}

// Colours follow the `jared` vim colourscheme. Text with no colour set
// is drawn in the scheme's Normal colours (see `NORMAL_FG`/`NORMAL_BG`).
pub const NORMAL_FG: u8 = 250;
pub const NORMAL_BG: u8 = 235;
const WINDOW: u8 = 240;
const RED: u8 = 167;
const ORANGE: u8 = 173;
const YELLOW: u8 = 222;
const GREEN: u8 = 114;
const AQUA: u8 = 109;
const BLUE: u8 = 75;
const TEXT: Style = Style { fg: None, bg: None, bold: false, rgb: (None, None), underline: false };
const DIM: Style = Style::fg(245);
const LINE_NR: Style = Style::fg(87);
const LINE_NR_CUR: Style = Style::fg(87).bold();
const TILDE: Style = Style::fg(239);
const SEARCH: Style = Style::on(NORMAL_BG, YELLOW);
/// The match a `:s///c` is asking about.
const CONFIRM: Style = Style::on(NORMAL_BG, ORANGE);
const BRACKET_BG: u8 = 239;
const COLUMN_BG: u8 = 4;
const BAR: Style = Style::on(NORMAL_FG, WINDOW);
const BAR_ACTIVE: Style = TEXT.bold();
const SEPARATOR: Style = Style::on(WINDOW, WINDOW);
const TREE_DIR: Style = Style::fg(BLUE).bold();
const TREE_OPEN: Style = Style::fg(231).bold();
const POPUP: Style = Style { fg: None, bg: Some(239), bold: false, rgb: (None, None), underline: false };
const POPUP_BORDER: Style = Style::on(246, 239);
const POPUP_SEL: Style = Style { fg: None, bg: Some(236), bold: false, rgb: (None, None), underline: false };
const POPUP_MATCH: Style = Style::on(YELLOW, 239).bold();
const OVERLAY: Style = Style { fg: None, bg: Some(236), bold: false, rgb: (None, None), underline: false };
const OVERLAY_TITLE: Style = Style::on(NORMAL_FG, WINDOW);
const STATUS: Style = Style::on(YELLOW, WINDOW);
const STATUS_ERR: Style = Style::on(RED, WINDOW).bold();
/// The marked column, counted from zero (column 80 on screen).
const MARK_COL: usize = 79;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// `'\0'` marks the second half of a wide char.
    pub ch: char,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
    pub shape: CursorShape,
}

impl Frame {
    fn new(w: usize, h: usize) -> Frame {
        Frame { w, h, cells: vec![Cell { ch: ' ', style: TEXT }; w * h], cursor: None, shape: CursorShape::Block }
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        &self.cells[y * self.w..(y + 1) * self.w]
    }

    fn put(&mut self, x: usize, y: usize, ch: char, style: Style) {
        if x < self.w && y < self.h {
            self.cells[y * self.w + x] = Cell { ch, style };
        }
    }

    /// Write a string, returning the column after it.
    fn text(&mut self, mut x: usize, y: usize, s: &str, style: Style) -> usize {
        for c in s.chars() {
            let w = char_width(c, 0).min(2);
            if x + w > self.w {
                break;
            }
            self.put(x, y, c, style);
            if w == 2 {
                self.put(x + 1, y, '\0', style);
            }
            x += w;
        }
        x
    }

    fn fill(&mut self, y: usize, style: Style) {
        for x in 0..self.w {
            self.put(x, y, ' ', style);
        }
    }

    /// Row as plain text, for tests.
    #[cfg(test)]
    pub fn line(&self, y: usize) -> String {
        self.row(y).iter().filter(|c| c.ch != '\0').map(|c| c.ch).collect::<String>().trim_end().to_string()
    }
}

pub fn gutter_width(b: &Buffer) -> usize {
    b.lines().to_string().len().max(3) + 1
}

/// Where each char of a wrapped line goes: (row, x, width). A final entry
/// gives the position just past the end of the line.
pub fn wrap(s: &str, tw: usize) -> (Vec<(usize, usize, usize)>, usize) {
    let mut out = Vec::with_capacity(s.len() + 1);
    let (mut row, mut x, mut v) = (0, 0, 0);
    for c in s.chars() {
        let w = char_width(c, v).min(tw);
        if x + w > tw {
            row += 1;
            x = 0;
        }
        out.push((row, x, w));
        x += w;
        v += w;
    }
    out.push((row, x.min(tw.saturating_sub(1)), 1));
    (out, row + 1)
}

/// Screen rows a line takes up when wrapped to `tw` columns.
pub fn rows_of(s: &str, tw: usize) -> usize {
    let (mut row, mut x, mut v) = (0, 0, 0);
    for c in s.chars() {
        let w = char_width(c, v).min(tw);
        if x + w > tw {
            row += 1;
            x = 0;
        }
        x += w;
        v += w;
    }
    row + 1
}

pub fn render(ed: &Editor) -> Frame {
    let (w, h) = (ed.size.0 as usize, ed.size.1 as usize);
    let mut f = Frame::new(w, h);
    if w < 8 || h < 3 {
        return f;
    }
    buffer_bar(ed, &mut f);
    for (i, win) in ed.wins.iter().enumerate() {
        let focused = i == ed.focus && !ed.tree_focus;
        window(ed, &mut f, win, focused);
        if let Some(y) = win.label {
            let b = &ed.bufs[win.buf];
            let style = if focused { STATUS } else { BAR };
            let (x0, x1) = (win.rect.x as usize, (win.rect.x + win.rect.w) as usize);
            (x0..x1).for_each(|x| f.put(x, y as usize, ' ', style));
            let label: String = format!(" {}{}", b.name(), if b.modified() { "+" } else { "" }).chars().take(x1 - x0).collect();
            f.text(x0, y as usize, &label, style);
        }
    }
    for sep in &ed.seps {
        for y in sep.y..sep.y + sep.h {
            f.put(sep.x as usize, y as usize, '│', SEPARATOR);
        }
    }
    if let Some(tree) = &ed.tree {
        file_tree(ed, &mut f, tree);
    }
    if let Some(wild) = &ed.wild {
        f.fill(h - 2, BAR);
        f.text(1, h - 2, wild, BAR);
    }
    status_line(ed, &mut f);
    if ed.tree_focus && ed.mode != Mode::Command && ed.tree.as_ref().is_some_and(|t| t.prompt.is_none()) {
        // The tree marks its selection itself.
        f.cursor = None;
    }
    if let (Some(c), Some((cx, cy))) = (&ed.complete, f.cursor) {
        completions(&mut f, c, cx as usize, cy as usize);
    }
    if let Some(p) = &ed.panel {
        text_panel(ed, &mut f, p);
    }
    if let Some(p) = &ed.picker {
        picker(ed, &mut f, p);
    }
    f.shape = if ed.picker.is_some() || ed.mode == Mode::Insert || ed.mode == Mode::Command { CursorShape::Bar } else { CursorShape::Block };
    if let (true, Some(t)) = (ed.term_open, &ed.terminal) {
        terminal_pane(&mut f, t);
    }
    f
}

/// The terminal pane: a title row, then the shell's screen, sitting on
/// the status line.
fn terminal_pane(f: &mut Frame, t: &crate::term::Terminal) {
    use crate::term::Paint;
    let screen = t.screen();
    let rows = screen.rows.len();
    let Some(y0) = f.h.checked_sub(rows + 1) else { return };
    if y0 > 0 {
        let top = y0 - 1;
        f.fill(top, OVERLAY_TITLE);
        let title = if t.title.is_empty() { " terminal".to_string() } else { format!(" terminal · {}", t.title) };
        let hint = if screen.scrolled > 0 {
            format!("{} lines back · PgDn returns · Ctrl-\\ hides ", screen.scrolled)
        } else {
            "PgUp looks back · Ctrl-\\ hides ".to_string()
        };
        let room = f.w.saturating_sub(hint.chars().count() + 2);
        let title: String = title.chars().take(room).collect();
        f.text(0, top, &title, OVERLAY_TITLE);
        if f.w > hint.chars().count() {
            f.text(f.w - hint.chars().count(), top, &hint, Style { fg: Some(245), ..OVERLAY_TITLE });
        }
    }
    for (y, row) in screen.rows.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            let mut style = Style { bold: cell.bold, underline: cell.underline, ..TEXT };
            match cell.fg {
                Paint::Default => {}
                Paint::Index(i) => style.fg = Some(i),
                Paint::Rgb(r, g, b) => style.rgb.0 = Some((r, g, b)),
            }
            match cell.bg {
                Paint::Default => {}
                Paint::Index(i) => style.bg = Some(i),
                Paint::Rgb(r, g, b) => style.rgb.1 = Some((r, g, b)),
            }
            // The second half of a wide character is not printed.
            f.put(x, y0 + y, if cell.spacer { '\0' } else { cell.ch }, style);
        }
    }
    f.cursor = screen.cursor.map(|(x, y, _)| (x as u16, (y0 + y) as u16));
    if let Some((_, _, bar)) = screen.cursor {
        f.shape = if bar { CursorShape::Bar } else { CursorShape::Block };
    }
}

fn file_tree(ed: &Editor, f: &mut Frame, tree: &Tree) {
    let r = ed.tree_rect;
    let (x0, y0, w) = (r.x as usize, r.y as usize, r.w as usize);
    for row in 0..r.h as usize {
        let Some(item) = tree.items.get(tree.top + row) else { break };
        let y = y0 + row;
        let status = if item.up { None } else { tree.status(&item.path) };
        let buffer = ed.bufs.iter().find(|b| b.path.as_deref() == Some(item.path.as_path()));
        let mut style = match (item.dir, status, buffer.is_some()) {
            (_, Some('!'), _) => DIM,
            (true, _, _) => TREE_DIR,
            (_, _, true) => TREE_OPEN,
            _ => TEXT,
        };
        let mut mark = match status {
            Some('!') | None => DIM,
            Some('?') | Some('A') => Style::fg(GREEN),
            Some('D') | Some('U') => Style::fg(RED),
            Some(_) => Style::fg(ORANGE),
        };
        if tree.sel == tree.top + row {
            let bg = Some(if ed.tree_focus { 239 } else { 237 });
            (x0..x0 + w).for_each(|x| f.put(x, y, ' ', Style { bg, ..TEXT }));
            style.bg = bg;
            mark.bg = bg;
        }
        f.put(x0, y, status.filter(|c| *c != '!').unwrap_or(' '), mark);
        let arrow = match (item.dir, tree.is_expanded(&item.path)) {
            _ if item.up => "",
            (true, true) => "▾ ",
            (true, false) => "▸ ",
            _ => "  ",
        };
        let suffix = if item.up { "" } else if item.dir { "/" } else if buffer.is_some_and(|b| b.modified()) { "+" } else { "" };
        let line = format!("{}{arrow}{}{suffix}", "  ".repeat(item.depth), item.name);
        let line: String = line.chars().take(w.saturating_sub(3)).collect();
        f.text(x0 + 2, y, &line, style);
    }
}

fn picker(ed: &Editor, f: &mut Frame, p: &Picker) {
    let r = crate::picker::popup_rect(ed.size);
    let (x0, y0, w, h) = (r.x as usize, r.y as usize, r.w as usize, r.h as usize);
    if w < 10 || h < 4 {
        return;
    }
    // Frame.
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let edge_x = x == x0 || x == x0 + w - 1;
            let ch = match (y - y0, edge_x) {
                (0, _) if x == x0 => '┌',
                (0, true) => '┐',
                (0, false) => '─',
                (2, _) if x == x0 => '├',
                (2, true) => '┤',
                (2, false) => '─',
                (d, _) if d == h - 1 && x == x0 => '└',
                (d, true) if d == h - 1 => '┘',
                (d, false) if d == h - 1 => '─',
                (_, true) => '│',
                _ => ' ',
            };
            f.put(x, y, ch, if ch == ' ' { POPUP } else { POPUP_BORDER });
        }
    }
    let title = match (p.kind, &p.grep) {
        (PickKind::Files, _) => format!("Files {}/{}", p.matches.len(), p.items.len()),
        (PickKind::Buffers, _) => format!("Buffers {}/{}", p.matches.len(), p.items.len()),
        (PickKind::Grep, Some(g)) if g.searching => format!("Grep {} searching…", g.hits.len()),
        (PickKind::Grep, Some(g)) if g.capped => format!("Grep {}+ (stopped at the limit)", g.hits.len()),
        (PickKind::Grep, _) if p.query.chars().count() < 2 => "Grep: type a pattern".to_string(),
        (PickKind::Grep, _) => format!("Grep {}", p.matches.len()),
    };
    f.text(x0 + 2, y0, &format!(" {title} "), POPUP_BORDER);
    // Query, keeping its end in view.
    let room = w - 6;
    let skip = p.query.chars().count().saturating_sub(room);
    let shown: String = p.query.chars().skip(skip).collect();
    f.text(x0 + 2, y0 + 1, ">", POPUP_MATCH);
    let cx = f.text(x0 + 4, y0 + 1, &shown, POPUP);
    f.cursor = Some((cx as u16, (y0 + 1) as u16));

    let current = ed.win().buf;
    for row in 0..h - 4 {
        let Some(m) = p.matches.get(p.top + row) else { break };
        let y = y0 + 3 + row;
        let selected = p.top + row == p.sel;
        let base = if selected { POPUP_SEL } else { POPUP };
        if selected {
            (x0 + 1..x0 + w - 1).for_each(|x| f.put(x, y, ' ', base));
            f.put(x0 + 1, y, '>', Style { fg: POPUP_MATCH.fg, bold: true, ..base });
        }
        let mut text: Vec<char> = p.items[m.item].chars().collect();
        if p.kind == PickKind::Buffers && ed.bufs.get(m.item).is_some_and(|b| b.modified()) {
            text.push('+');
        }
        // Long paths lose their start, since the end says more.
        let room = w - 5;
        // Grep rows start with the place, so they keep their start.
        let cut = if p.kind == PickKind::Grep { 0 } else { text.len().saturating_sub(room.saturating_sub(1)) };
        let mut x = x0 + 3;
        if cut > 0 {
            f.put(x, y, '…', base);
            x += 1;
        }
        for (i, &c) in text.iter().enumerate().skip(cut) {
            let mut style = base;
            if m.positions.contains(&i) {
                style.fg = POPUP_MATCH.fg;
                style.bold = true;
            } else if p.kind == PickKind::Buffers && m.item == current {
                style.bold = true;
            }
            let cw = char_width(c, 0).min(2);
            if x + cw > x0 + w - 1 {
                break;
            }
            f.put(x, y, c, style);
            if cw == 2 {
                f.put(x + 1, y, '\0', style);
            }
            x += cw;
        }
    }
}

fn buffer_bar(ed: &Editor, f: &mut Frame) {
    f.fill(0, BAR);
    let current = ed.win().buf;
    let mut x = 0;
    for (i, b) in ed.bufs.iter().enumerate() {
        let style = if i == current { BAR_ACTIVE } else { BAR };
        let label = format!(" {}{} ", b.name(), if b.modified() { "+" } else { "" });
        x = f.text(x, 0, &label, style);
        x = f.text(x, 0, "│", BAR);
    }
}

fn status_line(ed: &Editor, f: &mut Frame) {
    let y = f.h - 1;
    if let (Mode::Command, Some(c)) = (ed.mode, &ed.cmd) {
        let shown = format!("{}{}", c.kind, c.text);
        // Keep the end of a long command in view.
        let skip = shown.chars().count().saturating_sub(f.w - 1);
        let visible: String = shown.chars().skip(skip).collect();
        let x = f.text(0, y, &visible, TEXT);
        f.cursor = Some((x as u16, y as u16));
        return;
    }
    if let Some(p) = ed.tree.as_ref().filter(|_| ed.tree_focus).and_then(|t| t.prompt.as_ref()) {
        let x = f.text(0, y, &format!("{}{}", p.label, p.text), TEXT);
        f.cursor = Some((x as u16, y as u16));
        return;
    }
    f.fill(y, STATUS);
    if let Some(tree) = ed.tree.as_ref().filter(|_| ed.tree_focus && !ed.term_open) {
        let mut x = f.text(0, y, " TREE ", Style::on(NORMAL_BG, AQUA).bold());
        let shown = tree.selected().map_or(String::new(), |i| tree.relative(&i.path));
        x = f.text(x, y, &format!(" {shown} "), STATUS);
        if let Some((msg, err)) = &ed.msg {
            f.text(x + 1, y, msg, if *err { STATUS_ERR } else { STATUS });
        }
        return;
    }
    let (label, colour) = match ed.mode {
        _ if ed.term_open => ("TERMINAL", AQUA),
        Mode::Normal | Mode::Command => ("NORMAL", BLUE),
        Mode::Insert if ed.ins.replace => ("REPLACE", RED),
        Mode::Insert => ("INSERT", GREEN),
        Mode::Visual(VKind::Char) => ("VISUAL", ORANGE),
        Mode::Visual(VKind::Line) => ("V-LINE", ORANGE),
        Mode::Visual(VKind::Block) => ("V-BLOCK", ORANGE),
    };
    let mut x = f.text(0, y, &format!(" {label} "), Style::on(NORMAL_BG, colour).bold());
    let b = ed.buf();
    let p = ed.cur();
    // A question being asked needs the room more than the file name does.
    let name = if ed.confirm.is_some() { String::new() } else { format!("{}{}  ", b.name(), if b.modified() { "+" } else { "" }) };
    let file = format!(" {name}{}:{} ", p.line + 1, b.vcol(p) + 1);
    x = f.text(x, y, &file, STATUS);
    let pending: String = ed.pending.iter().map(|k| k.show()).collect();
    let diags = b.path.as_deref().map(|p| ed.diags(p)).unwrap_or_default();
    let errors = diags.iter().filter(|d| d.error).count();
    let mut counts = String::new();
    if errors > 0 {
        counts.push_str(&format!("{errors} err  "));
    }
    if diags.len() > errors {
        counts.push_str(&format!("{} warn  ", diags.len() - errors));
    }
    let server = match ed.lsp_state() {
        Some(true) => " lsp",
        Some(false) => " lsp…",
        None => "",
    };
    let lang = b.syntax.as_ref().map_or(String::new(), |s| format!("{}{server}  ", s.lang.name));
    let right = format!("{pending}  {counts}{lang}{}% ", (p.line + 1) * 100 / b.lines());
    let len = right.chars().count();
    // With nothing else to say, describe the problem on the cursor's line.
    let on_line = diags.iter().find(|d| d.line == p.line).map(|d| (d.text.clone(), d.error));
    let shown = ed.msg.clone().or(on_line);
    if let Some((msg, err)) = &shown {
        let room = f.w.saturating_sub(x + len + 3);
        let cut: String = if ed.msg.is_some() { msg.clone() } else { msg.chars().take(room).collect() };
        f.text(x + 1, y, &cut, if *err { STATUS_ERR } else { STATUS });
    }
    if len + x + 2 < f.w {
        f.text(f.w - len, y, &right, STATUS);
    }
}

/// The completion list, just below the cursor (above it near the bottom).
fn completions(f: &mut Frame, c: &Complete, cx: usize, cy: usize) {
    const ROWS: usize = 8;
    let n = c.items.len();
    let rows = n.min(ROWS);
    let top = c.sel.unwrap_or(0).saturating_sub(ROWS - 1).min(n - rows);
    let shown = &c.items[top..top + rows];
    let label_w = shown.iter().map(|i| i.label.chars().count()).max().unwrap_or(0);
    let detail_w = shown.iter().map(|i| i.detail.chars().count()).max().unwrap_or(0).min(40);
    let width = (label_w + 2 + if detail_w > 0 { detail_w + 1 } else { 0 }).min(f.w);
    let typed = c.sel.map_or(c.prefix.chars().count(), |i| c.items[i].text.chars().count());
    let x0 = cx.saturating_sub(typed + 1).min(f.w - width);
    let y0 = if cy + 1 + rows < f.h { cy + 1 } else { cy.saturating_sub(rows) };
    for (row, item) in shown.iter().enumerate() {
        let style = if c.sel == Some(top + row) { Style::on(239, NORMAL_FG) } else { POPUP };
        let y = y0 + row;
        (x0..x0 + width).for_each(|x| f.put(x, y, ' ', style));
        let label: String = item.label.chars().take(width.saturating_sub(2)).collect();
        f.text(x0 + 1, y, &label, style);
        if detail_w > 0 && label_w + 3 + detail_w <= width {
            let detail: String = item.detail.chars().take(detail_w).collect();
            f.text(x0 + label_w + 2, y, &detail, Style { fg: Some(if c.sel == Some(top + row) { 239 } else { 246 }), ..style });
        }
    }
}

/// What the bottom panel shows.
struct PanelView<'a> {
    title: String,
    state: String,
    colour: u8,
    count: usize,
    line: &'a dyn Fn(usize) -> &'a str,
    scroll: usize,
    empty: &'a str,
    note: &'a str,
    diff: bool,
}

/// The panel is anchored above the status line and only as tall as its
/// text needs.
fn bottom_panel(ed: &Editor, f: &mut Frame, v: PanelView) {
    let w = f.w;
    let max_rows = ed.overlay_rows().max(1);
    let inner = w.saturating_sub(2).max(1);
    // Wrap lines from the bottom up until the panel is full.
    let mut rows: Vec<(String, Style)> = Vec::new();
    let end = v.count.saturating_sub(v.scroll.min(v.count.saturating_sub(1)));
    for i in (0..end).rev() {
        let text = (v.line)(i);
        let style = match text.chars().next() {
            Some('+') if v.diff => Style { fg: Some(GREEN), ..OVERLAY },
            Some('-') if v.diff => Style { fg: Some(RED), ..OVERLAY },
            Some('@') if v.diff => Style { fg: Some(AQUA), ..OVERLAY },
            _ => OVERLAY,
        };
        let mut wrapped = vec![String::new()];
        let mut x = 0;
        for c in text.chars() {
            let cw = if c == '\t' { 8 - x % 8 } else { char_width(c, x).min(2) };
            if x + cw > inner {
                wrapped.push(String::new());
                x = 0;
            }
            let row = wrapped.last_mut().unwrap();
            if c == '\t' {
                row.push_str(&" ".repeat(cw));
            } else {
                row.push(c);
            }
            x += cw;
        }
        rows.extend(wrapped.into_iter().rev().map(|r| (r, style)));
        if rows.len() >= max_rows {
            break;
        }
    }
    rows.truncate(max_rows);
    rows.reverse();
    if rows.is_empty() {
        rows.push((v.empty.to_string(), OVERLAY));
    }

    let top = (f.h - 1).saturating_sub(rows.len() + 1).max(1);
    f.fill(top, OVERLAY_TITLE);
    let x = f.text(1, top, &format!("{} ", v.title), OVERLAY_TITLE.bold());
    let x = f.text(x + 1, top, &v.state, Style { fg: Some(v.colour), ..OVERLAY_TITLE });
    let mut hint = String::from("j/k scroll · any other key closes ");
    if v.scroll > 0 {
        hint = format!("↑{} lines · {hint}", v.scroll);
    }
    hint = format!("{}{hint}", v.note);
    let hl = hint.chars().count();
    if x + hl + 2 < w {
        f.text(w - hl, top, &hint, OVERLAY_TITLE);
    }
    for (i, (row, style)) in rows.iter().enumerate() {
        let y = top + 1 + i;
        if y >= f.h - 1 {
            break;
        }
        f.fill(y, OVERLAY);
        f.text(1, y, row, *style);
    }
    f.cursor = None;
}

fn text_panel(ed: &Editor, f: &mut Frame, p: &Panel) {
    let view = PanelView {
        title: p.title.clone(),
        state: String::new(),
        colour: NORMAL_FG,
        count: p.lines.len(),
        line: &|i| p.lines[i].as_str(),
        scroll: p.scroll,
        empty: "",
        note: "",
        diff: p.diff,
    };
    bottom_panel(ed, f, view);
}

fn window(ed: &Editor, f: &mut Frame, win: &Window, focused: bool) {
    let b = &ed.bufs[win.buf];
    let r = win.rect;
    let gw = gutter_width(b);
    let tw = (r.w as usize).saturating_sub(gw).max(1);
    let (x0, y0, h) = (r.x as usize, r.y as usize, r.h as usize);
    let cur = win.cur.pos;

    let sel = match ed.mode {
        Mode::Visual(_) if focused => Some(ed.selection()),
        _ => None,
    };
    let search = ed.search.visible();
    // Highlight the bracket under the cursor and its partner.
    let brackets: Option<(Pos, Pos)> = if focused && sel.is_none() && cur.col < b.line_len(cur.line) {
        let idx = b.idx(cur);
        b.match_bracket(idx, 20_000).map(|m| (cur, b.pos(m)))
    } else {
        None
    };

    let syntax = b.syntax.as_ref().map(|s| s.spans(win.top, win.top + h));
    let diags = b.path.as_deref().map(|p| ed.diags(p)).unwrap_or_default();

    let mut y = 0;
    let mut line = win.top;
    while y < h {
        if line >= b.lines() {
            f.put(x0, y0 + y, '~', TILDE);
            y += 1;
            continue;
        }
        let s = b.line_string(line);
        let chars: Vec<char> = s.chars().collect();
        let (cells, rows) = wrap(&s, tw);

        let nr = format!("{:>width$} ", line + 1, width = gw - 1);
        // A line with a reported problem has its number in red or yellow.
        let nr_style = match diags.iter().filter(|d| d.line == line).map(|d| d.error).max() {
            Some(true) => Style::fg(RED).bold(),
            Some(false) => Style::fg(YELLOW).bold(),
            None if line == cur.line && focused => LINE_NR_CUR,
            None => LINE_NR,
        };
        f.text(x0, y0 + y, &nr, nr_style);
        // Git change marks go in the column between number and text.
        if let Some(sign) = b.sign(line) {
            let colour = match sign {
                '+' => GREEN,
                '~' => YELLOW,
                _ => RED,
            };
            f.put(x0 + gw - 1, y0 + y, sign, Style::fg(colour).bold());
        }

        // Per-char highlight, weakest first.
        let mut styles = vec![TEXT; chars.len() + 1];
        if let Some(spans) = syntax.as_ref().and_then(|s| s.get(line - win.top)).filter(|s| !s.is_empty()) {
            // Spans are in bytes; text positions here are in chars.
            let offsets: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
            for (bytes, style) in spans {
                let from = offsets.partition_point(|&o| o < bytes.start);
                let to = offsets.partition_point(|&o| o < bytes.end);
                styles[from..to].fill(*style);
            }
        }
        if let Some(re) = search {
            let mut col = 0;
            let mut byte = 0;
            for m in re.find_iter(&s) {
                if m.is_empty() {
                    continue;
                }
                col += s[byte..m.start()].chars().count();
                let n = s[m.start()..m.end()].chars().count();
                styles[col..col + n].fill(SEARCH);
                col += n;
                byte = m.end();
            }
        }
        if focused
            && let Some((l, c0, c1)) = ed.confirm_span()
            && l == line {
                styles[c0..c1.min(chars.len())].fill(CONFIRM);
            }
        if let Some((a, z)) = brackets {
            for p in [a, z] {
                if p.line == line && p.col < chars.len() {
                    styles[p.col].bg = Some(BRACKET_BG);
                }
            }
        }
        if let Some(sel) = &sel
            && let Some((c0, c1, eol)) = ed.sel_on_line(sel, line) {
                // Like the scheme's Visual: reverse video, so each
                // character's colour becomes its background.
                let n = chars.len();
                for i in (c0..c1).chain(n..n + usize::from(eol && c1 <= n)) {
                    let st = &mut styles[i];
                    st.bg = Some(st.fg.unwrap_or(NORMAL_FG));
                    st.fg = Some(NORMAL_BG);
                }
            }

        // The column marker sits behind the text on the first row.
        if tw > MARK_COL && y < h {
            f.put(x0 + gw + MARK_COL, y0 + y, ' ', Style { bg: Some(COLUMN_BG), ..TEXT });
        }
        let mut v = 0;
        for (i, &c) in chars.iter().enumerate() {
            let (row, x, w) = cells[i];
            if y + row >= h {
                break;
            }
            let mut style = styles[i];
            if row == 0 && x <= MARK_COL && MARK_COL < x + w && style.bg.is_none() {
                style.bg = Some(COLUMN_BG);
            }
            let (px, py) = (x0 + gw + x, y0 + y + row);
            match c {
                '\t' => (0..w).for_each(|k| f.put(px + k, py, ' ', style)),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    f.put(px, py, '^', TILDE);
                    f.put(px + 1, py, ((c as u8) ^ 0x40) as char, TILDE);
                }
                c => {
                    f.put(px, py, c, style);
                    if w == 2 {
                        f.put(px + 1, py, '\0', style);
                    }
                }
            }
            v += char_width(c, v);
        }
        let _ = v;
        let (erow, ex, _) = cells[chars.len()];
        if styles[chars.len()].bg.is_some() && y + erow < h && (chars.is_empty() || ex + 1 < tw) {
            let ex = if chars.is_empty() { 0 } else { cells[chars.len() - 1].1 + cells[chars.len() - 1].2 };
            if ex < tw {
                f.put(x0 + gw + ex, y0 + y + erow, ' ', styles[chars.len()]);
            }
        }

        if focused && line == cur.line && ed.mode != Mode::Command {
            let (row, x, _) = cells[cur.col.min(chars.len())];
            // Past the last char, the cursor sits right after it.
            let x = if cur.col >= chars.len() && !chars.is_empty() {
                let (_, lx, lw) = cells[chars.len() - 1];
                (lx + lw).min(tw - 1)
            } else {
                x
            };
            if y + row < h {
                f.cursor = Some(((x0 + gw + x) as u16, (y0 + y + row) as u16));
            }
        }
        y += rows;
        line += 1;
    }
}
