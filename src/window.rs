//! Splits: creating, closing and moving between windows.

use crate::editor::{Editor, Window};
use crate::key::Key;
use crate::layout::{Dir, Node, Rect};

pub const TREE_WIDTH: u16 = 30;
const TREE_MIN: u16 = 10;
const TREE_STEP: u16 = 5;

impl Editor {
    /// The widest the tree may be: it leaves the text 20 columns, or
    /// half of a very narrow screen.
    fn tree_max(&self) -> u16 {
        let w = self.size.0;
        (w / 2).max(w.saturating_sub(20))
    }

    /// `>` and `<` in the tree: make it wider or narrower.
    pub fn resize_tree(&mut self, wider: bool) {
        let now = self.tree_width.min(self.tree_max());
        let to = if wider { now + TREE_STEP } else { now.saturating_sub(TREE_STEP) };
        self.tree_width = to.min(self.tree_max()).max(TREE_MIN.min(self.tree_max()));
        self.relayout();
    }

    /// Recompute where the file tree and every window sit on screen.
    pub fn relayout(&mut self) {
        let (w, h) = self.size;
        // Row 0 is the buffer bar and the last row is the status line.
        let mut area = Rect { x: 0, y: 1, w, h: h.saturating_sub(2) };
        self.seps.clear();
        if self.tree.is_some() {
            let tw = self.tree_width.min(self.tree_max());
            self.tree_rect = Rect { x: 0, y: 1, w: tw, h: area.h };
            self.seps.push(Rect { x: tw, y: 1, w: 1, h: area.h });
            area.x = tw + 1;
            area.w = w.saturating_sub(tw + 1);
        }
        let mut out = Vec::new();
        self.layout.place(area, &mut out, &mut self.seps);
        // With several windows, each gives its last row to a name bar.
        let several = out.len() > 1;
        for (id, mut rect) in out {
            let win = &mut self.wins[id];
            win.label = None;
            if several && rect.h > 1 {
                rect.h -= 1;
                win.label = Some(rect.y + rect.h);
            }
            win.rect = rect;
        }
    }

    /// Split the focused window; the new one shows the same buffer and
    /// takes focus.
    pub fn split(&mut self, dir: Dir) {
        let w = self.win();
        let new = Window { buf: w.buf, cur: w.cur, top: w.top, rect: Rect::default(), label: None };
        self.wins.push(new);
        let id = self.wins.len() - 1;
        self.layout.split(self.focus, dir, id);
        self.focus = id;
        self.tree_focus = false;
        self.relayout();
    }

    /// Close the focused window. Its buffer stays open. Returns false if
    /// it is the only window.
    pub fn close_window(&mut self) -> bool {
        if self.wins.len() == 1 {
            return false;
        }
        let id = self.focus;
        let order = self.layout.leaves();
        let at = order.iter().position(|&w| w == id).unwrap_or(0);
        let (buf, cur, top) = (self.win().buf, self.cur(), self.win().top);
        self.bufs[buf].saved_cursor = cur;
        self.bufs[buf].saved_top = top;
        self.wins.remove(id);
        self.layout.remove(id);
        let order = self.layout.leaves();
        self.focus = order[at.saturating_sub(1).min(order.len() - 1)];
        self.relayout();
        true
    }

    /// Close every window but the focused one.
    pub fn only(&mut self) {
        let keep = self.wins.swap_remove(self.focus);
        self.wins = vec![keep];
        self.layout = Node::Leaf(0);
        self.focus = 0;
        self.relayout();
    }

    /// Move focus to the next pane: the windows in reading order, then
    /// the file tree if it is open.
    pub fn cycle_focus(&mut self, forward: bool) {
        let order = self.layout.leaves();
        let stops = order.len() + usize::from(self.tree.is_some());
        let at = if self.tree_focus { order.len() } else { order.iter().position(|&w| w == self.focus).unwrap_or(0) };
        let next = if forward { (at + 1) % stops } else { (at + stops - 1) % stops };
        self.tree_focus = next == order.len();
        if !self.tree_focus {
            self.focus = order[next];
        }
    }

    /// Move focus to the pane in a direction (`h`, `j`, `k` or `l`).
    fn focus_dir(&mut self, dir: char) {
        // Start from the cursor's place on screen.
        let (from, y, x) = if self.tree_focus {
            let r = self.tree_rect;
            let row = self.tree.as_ref().map_or(0, |t| t.sel.saturating_sub(t.top)) as u16;
            (r, r.y + row.min(r.h.saturating_sub(1)), r.x)
        } else {
            let w = self.win();
            let row = (self.cur().line.saturating_sub(w.top) as u16).min(w.rect.h.saturating_sub(1));
            (w.rect, w.rect.y + row, w.rect.x)
        };
        // Window rectangles include their name bar here.
        let full = |w: &Window| Rect { h: w.rect.h + u16::from(w.label.is_some()), ..w.rect };
        let mut best: Option<(u16, Option<usize>)> = None;
        let mut consider = |r: Rect, target: Option<usize>| {
            let spans_y = r.y <= y && y < r.y + r.h;
            let spans_x = r.x <= x && x < r.x + r.w;
            let distance = match dir {
                'l' if r.x >= from.x + from.w && spans_y => r.x - from.x,
                'h' if r.x + r.w <= from.x && spans_y => from.x - r.x,
                'j' if r.y >= from.y + from.h && spans_x => r.y - from.y,
                'k' if r.y + r.h <= from.y && spans_x => from.y - r.y,
                _ => return,
            };
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, target));
            }
        };
        for (i, w) in self.wins.iter().enumerate() {
            if self.tree_focus || i != self.focus {
                consider(full(w), Some(i));
            }
        }
        if self.tree.is_some() && !self.tree_focus {
            consider(self.tree_rect, None);
        }
        match best {
            Some((_, Some(i))) => {
                self.focus = i;
                self.tree_focus = false;
            }
            Some((_, None)) => self.tree_focus = true,
            None => {}
        }
    }

    /// `Ctrl-w` followed by a key.
    pub fn win_cmd(&mut self, k: Key) {
        let c = match k {
            Key::Char(c) | Key::Ctrl(c) => c,
            Key::Backspace => 'h',
            Key::Enter => 'j',
            _ => return,
        };
        match c {
            'w' => self.cycle_focus(true),
            'W' | 'p' => self.cycle_focus(false),
            's' => self.split(Dir::Column),
            'v' => self.split(Dir::Row),
            'c' => {
                self.close_window();
            }
            'q' => self.exec_ex("q"),
            'o' => self.only(),
            'h' | 'j' | 'k' | 'l' => self.focus_dir(c),
            _ => {}
        }
    }
}
