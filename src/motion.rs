//! Resolving motions to target positions.

use crate::buffer::Pos;
use crate::editor::Editor;
use crate::parse::Motion;
use crate::search;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MKind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// Take the wanted column from the new position.
    Col,
    /// Vertical move: leave the wanted column alone.
    Keep,
    /// Stick to the end of the line.
    Eol,
}

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub pos: Pos,
    pub kind: MKind,
    pub want: Want,
}

fn target(pos: Pos, kind: MKind) -> Option<Target> {
    Some(Target { pos, kind, want: Want::Col })
}

impl Editor {
    /// Where a motion lands, or `None` if it cannot move. `op` is true
    /// when an operator is waiting for the motion.
    pub fn motion(&mut self, m: &Motion, count: Option<usize>, op: bool) -> Option<Target> {
        use MKind::*;
        let n = count.unwrap_or(1);
        let cur = self.win().cur;
        let p = cur.pos;
        let last = self.buf().last_line();
        let len = self.buf().line_len(p.line);
        match *m {
            Motion::Left => {
                if p.col == 0 {
                    return None;
                }
                target(Pos::new(p.line, p.col.saturating_sub(n)), Exclusive)
            }
            Motion::Right => {
                let max = if op { len } else { len.saturating_sub(1) };
                if p.col >= max && !op {
                    return None;
                }
                target(Pos::new(p.line, (p.col + n).min(max)), Exclusive)
            }
            Motion::Down | Motion::Up => {
                let line = if *m == Motion::Down {
                    if p.line == last {
                        return None;
                    }
                    (p.line + n).min(last)
                } else {
                    if p.line == 0 {
                        return None;
                    }
                    p.line.saturating_sub(n)
                };
                let b = self.buf();
                let col = if cur.want == usize::MAX {
                    b.line_len(line).saturating_sub(1)
                } else {
                    b.col_at_vcol(line, cur.want)
                };
                Some(Target { pos: Pos::new(line, col), kind: Linewise, want: Want::Keep })
            }
            Motion::LineStart => target(Pos::new(p.line, 0), Exclusive),
            Motion::FirstNonBlank => target(Pos::new(p.line, self.buf().first_nonblank(p.line)), Exclusive),
            Motion::LineEnd => {
                let line = (p.line + n - 1).min(last);
                let col = self.buf().line_len(line).saturating_sub(1);
                Some(Target { pos: Pos::new(line, col), kind: Inclusive, want: Want::Eol })
            }
            Motion::WordFwd(big) => {
                let b = self.buf();
                let mut i = b.idx(p);
                for step in 0..n {
                    let next = b.word_fwd(i, big);
                    // Under an operator the last word stops at the end of
                    // its line instead of running on to the next line.
                    if op && step == n - 1 && b.pos(next).line != b.pos(i).line {
                        let line = b.pos(i).line;
                        i = b.idx(Pos::new(line, b.line_len(line)));
                    } else {
                        i = next;
                    }
                }
                target(b.pos(i), Exclusive)
            }
            Motion::WordBack(big) => {
                let b = self.buf();
                let mut i = b.idx(p);
                for _ in 0..n {
                    i = b.word_back(i, big);
                }
                target(b.pos(i), Exclusive)
            }
            Motion::WordEnd(big) => {
                let b = self.buf();
                let mut i = b.idx(p);
                for _ in 0..n {
                    i = b.word_end(i, big);
                }
                target(b.pos(i), Inclusive)
            }
            Motion::WordEndHere(big) => {
                let b = self.buf();
                let mut i = b.word_end_here(b.idx(p), big);
                for _ in 1..n {
                    i = b.word_end(i, big);
                }
                target(b.pos(i), Inclusive)
            }
            Motion::WordEndBack(big) => {
                let b = self.buf();
                let mut i = b.idx(p);
                for _ in 0..n {
                    i = b.word_end_back(i, big);
                }
                target(b.pos(i), Inclusive)
            }
            Motion::FileStart | Motion::FileEnd => {
                let line = match count {
                    Some(c) => c.saturating_sub(1).min(last),
                    None if *m == Motion::FileStart => 0,
                    None => last,
                };
                target(Pos::new(line, self.buf().first_nonblank(line)), Linewise)
            }
            Motion::Find { ch, fwd, till } => {
                self.last_find = Some((ch, fwd, till));
                self.find_char(ch, fwd, till, n, false)
            }
            Motion::RepeatFind { reverse } => {
                let (ch, fwd, till) = self.last_find?;
                self.find_char(ch, fwd != reverse, till, n, true)
            }
            Motion::MatchBracket => {
                let b = self.buf();
                if let Some(c) = count {
                    let line = ((c.min(100) * b.lines()).div_ceil(100)).saturating_sub(1).min(last);
                    return target(Pos::new(line, b.first_nonblank(line)), Linewise);
                }
                let line: Vec<char> = b.line_string(p.line).chars().collect();
                let col = (p.col..line.len()).find(|&i| "([{}])".contains(line[i]))?;
                let found = b.match_bracket(b.idx(Pos::new(p.line, col)), usize::MAX)?;
                target(b.pos(found), Inclusive)
            }
            Motion::ParaFwd => {
                let b = self.buf();
                let mut l = p.line;
                for _ in 0..n {
                    while l < last && b.line_len(l) == 0 {
                        l += 1;
                    }
                    while l < last && b.line_len(l) != 0 {
                        l += 1;
                    }
                }
                let ll = b.line_len(l);
                let col = if ll == 0 { 0 } else if op { ll } else { ll - 1 };
                let pos = Pos::new(l, col);
                if pos == p {
                    return None;
                }
                target(pos, Exclusive)
            }
            Motion::ParaBack => {
                let b = self.buf();
                let mut l = p.line;
                for _ in 0..n {
                    while l > 0 && b.line_len(l) == 0 {
                        l -= 1;
                    }
                    while l > 0 && b.line_len(l) != 0 {
                        l -= 1;
                    }
                }
                let pos = Pos::new(l, 0);
                if pos == p {
                    return None;
                }
                target(pos, Exclusive)
            }
            Motion::ScreenTop | Motion::ScreenMiddle | Motion::ScreenBottom => {
                let top = self.win().top;
                let bottom = self.bottom_line();
                let line = match *m {
                    Motion::ScreenTop => (top + n - 1).min(bottom),
                    Motion::ScreenBottom => bottom.saturating_sub(n - 1).max(top),
                    _ => (top + bottom) / 2,
                };
                target(Pos::new(line, self.buf().first_nonblank(line)), Linewise)
            }
            Motion::SearchNext { reverse } => {
                let Some(re) = self.search.regex.clone() else {
                    self.error("No previous search pattern");
                    return None;
                };
                let fwd = self.search.fwd != reverse;
                self.search.hl = true;
                let mut pos = p;
                for _ in 0..n {
                    match self.buf().find(&re, pos, fwd) {
                        Some(found) => pos = found,
                        None => {
                            self.error(format!("Pattern not found: {}", self.search.pattern));
                            return None;
                        }
                    }
                }
                target(pos, Exclusive)
            }
            Motion::SearchWord { fwd } => {
                let (start, word) = self.buf().word_at(p)?;
                let pattern = format!("\\<{}\\>", regex::escape(&word));
                let re = search::compile(&pattern)?;
                self.search.set(pattern, re.clone(), fwd);
                let mut pos = Pos::new(p.line, start);
                for _ in 0..n {
                    pos = self.buf().find(&re, pos, fwd)?;
                }
                target(pos, Exclusive)
            }
            Motion::Column => target(Pos::new(p.line, self.buf().col_at_vcol(p.line, n - 1)), Exclusive),
            Motion::LineOffset(dir) => {
                let line = match dir {
                    0 => (p.line + n - 1).min(last),
                    1 => {
                        if p.line == last {
                            return None;
                        }
                        (p.line + n).min(last)
                    }
                    _ => {
                        if p.line == 0 {
                            return None;
                        }
                        p.line.saturating_sub(n)
                    }
                };
                target(Pos::new(line, self.buf().first_nonblank(line)), Linewise)
            }
        }
    }

    fn find_char(&self, ch: char, fwd: bool, till: bool, n: usize, repeat: bool) -> Option<Target> {
        let p = self.cur();
        let line: Vec<char> = self.buf().line_string(p.line).chars().collect();
        // Repeating `t`/`T` skips a match right next to the cursor, which
        // would otherwise leave the cursor where it is.
        if fwd {
            let col = (p.col + 1..line.len())
                .filter(|&i| line[i] == ch && !(till && repeat && i == p.col + 1))
                .nth(n - 1)?;
            target(Pos::new(p.line, if till { col - 1 } else { col }), MKind::Inclusive)
        } else {
            let col = (0..p.col)
                .rev()
                .filter(|&i| line[i] == ch && !(till && repeat && i + 1 == p.col))
                .nth(n - 1)?;
            target(Pos::new(p.line, if till { col + 1 } else { col }), MKind::Exclusive)
        }
    }

    /// Move the cursor to a motion target.
    pub fn apply_target(&mut self, t: Target) {
        self.win_mut().cur.pos = t.pos;
        self.clamp();
        match t.want {
            Want::Keep => {}
            Want::Eol => self.win_mut().cur.want = usize::MAX,
            Want::Col => {
                let p = self.cur();
                let v = self.buf().vcol(p);
                self.win_mut().cur.want = v;
            }
        }
    }
}
