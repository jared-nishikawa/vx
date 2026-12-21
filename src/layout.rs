//! The window layout tree. Everything that draws or scrolls goes through
//! this tree; leaves hold window ids (indices into `Editor::wins`).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Children sit side by side.
    Row,
    /// Children are stacked.
    Column,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Leaf(usize),
    Split { dir: Dir, children: Vec<Node> },
}

impl Node {
    /// Assign a rectangle to every window in the tree. Side-by-side
    /// windows are one column apart; those gaps are returned in `seps`.
    pub fn place(&self, area: Rect, out: &mut Vec<(usize, Rect)>, seps: &mut Vec<Rect>) {
        match self {
            Node::Leaf(id) => out.push((*id, area)),
            Node::Split { dir, children } => {
                let n = children.len().max(1) as u16;
                let mut offset = 0;
                for (i, child) in children.iter().enumerate() {
                    let last = i as u16 == n - 1;
                    let rect = match dir {
                        Dir::Row => {
                            let total = area.w.saturating_sub(n - 1);
                            let w = if last { total.saturating_sub(offset) } else { total / n };
                            let r = Rect { x: area.x + offset + i as u16, y: area.y, w, h: area.h };
                            offset += w;
                            if !last {
                                seps.push(Rect { x: r.x + r.w, y: area.y, w: 1, h: area.h });
                            }
                            r
                        }
                        Dir::Column => {
                            let h = if last { area.h.saturating_sub(offset) } else { area.h / n };
                            let r = Rect { x: area.x, y: area.y + offset, w: area.w, h };
                            offset += h;
                            r
                        }
                    };
                    child.place(rect, out, seps);
                }
            }
        }
    }

    /// Window ids in reading order.
    pub fn leaves(&self) -> Vec<usize> {
        match self {
            Node::Leaf(id) => vec![*id],
            Node::Split { children, .. } => children.iter().flat_map(|c| c.leaves()).collect(),
        }
    }

    /// Put window `new` next to window `id`. A split in the same direction
    /// as its parent joins that parent instead of nesting.
    pub fn split(&mut self, id: usize, dir: Dir, new: usize) -> bool {
        match self {
            Node::Leaf(leaf) if *leaf == id => {
                *self = Node::Split { dir, children: vec![Node::Leaf(id), Node::Leaf(new)] };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { dir: d, children } => {
                if *d == dir
                    && let Some(i) = children.iter().position(|c| *c == Node::Leaf(id))
                {
                    children.insert(i + 1, Node::Leaf(new));
                    return true;
                }
                children.iter_mut().any(|c| c.split(id, dir, new))
            }
        }
    }

    /// Remove window `id` and shift higher ids down by one, matching its
    /// removal from the window list.
    pub fn remove(&mut self, id: usize) {
        if let Node::Split { children, .. } = self {
            children.retain(|c| *c != Node::Leaf(id));
            for c in children.iter_mut() {
                c.remove(id);
            }
            if children.len() == 1 {
                *self = children.remove(0);
                return;
            }
        }
        if let Node::Leaf(leaf) = self
            && *leaf > id
        {
            *leaf -= 1;
        }
    }
}
