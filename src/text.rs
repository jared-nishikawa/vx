//! Text analysis on a buffer: word boundaries, bracket matching and
//! text objects. Everything here is read-only.

use crate::buffer::{Buffer, Pos};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextObj {
    Word { big: bool },
    Paragraph,
    Pair(char, char),
    Quote(char),
}

/// 0 = whitespace, 1 = word, 2 = punctuation.
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

impl Buffer {
    fn cls(&self, i: usize, big: bool) -> u8 {
        class(self.ch(i), big)
    }

    /// The newline of an empty line; word motions stop on these.
    fn empty_line_at(&self, i: usize) -> bool {
        self.ch(i) == '\n' && (i == 0 || self.ch(i - 1) == '\n')
    }

    /// `w`: start of the next word.
    pub fn word_fwd(&self, start: usize, big: bool) -> usize {
        let n = self.len();
        let mut i = start;
        let c = self.cls(i, big);
        if c != 0 {
            while i < n && self.cls(i, big) == c {
                i += 1;
            }
        }
        while i < n && self.cls(i, big) == 0 {
            if i != start && self.empty_line_at(i) {
                break;
            }
            i += 1;
        }
        i.min(n - 1)
    }

    /// `b`: start of the previous word.
    pub fn word_back(&self, start: usize, big: bool) -> usize {
        if start == 0 {
            return 0;
        }
        let mut i = start - 1;
        while i > 0 && self.cls(i, big) == 0 && !self.empty_line_at(i) {
            i -= 1;
        }
        let c = self.cls(i, big);
        if c == 0 {
            return i;
        }
        while i > 0 && self.cls(i - 1, big) == c {
            i -= 1;
        }
        i
    }

    /// `e`: end of the current or next word.
    pub fn word_end(&self, start: usize, big: bool) -> usize {
        let n = self.len();
        let mut i = (start + 1).min(n - 1);
        while i < n - 1 && self.cls(i, big) == 0 {
            i += 1;
        }
        let c = self.cls(i, big);
        while i + 1 < n && self.cls(i + 1, big) == c && c != 0 {
            i += 1;
        }
        i
    }

    /// End of the word under `start`, without moving on to the next word.
    /// This is what `cw` uses.
    pub fn word_end_here(&self, start: usize, big: bool) -> usize {
        let n = self.len();
        let c = self.cls(start, big);
        let mut i = start;
        while i + 1 < n && self.cls(i + 1, big) == c && self.ch(i + 1) != '\n' {
            i += 1;
        }
        i
    }

    /// `ge`: end of the previous word.
    pub fn word_end_back(&self, start: usize, big: bool) -> usize {
        let mut i = start;
        let c = self.cls(i, big);
        if c != 0 {
            while i > 0 && self.cls(i, big) == c {
                i -= 1;
            }
            if self.cls(i, big) == c {
                return 0;
            }
        }
        while i > 0 && self.cls(i, big) == 0 && !self.empty_line_at(i) {
            i -= 1;
        }
        i
    }

    /// Find the bracket matching the one at `idx`, looking at most `limit`
    /// chars away.
    pub fn match_bracket(&self, idx: usize, limit: usize) -> Option<usize> {
        const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
        let c = self.ch(idx);
        let (open, close, fwd) = PAIRS.iter().find_map(|&(o, cl)| {
            if c == o {
                Some((o, cl, true))
            } else if c == cl {
                Some((o, cl, false))
            } else {
                None
            }
        })?;
        let mut depth = 0usize;
        if fwd {
            let end = self.len().min(idx.saturating_add(limit));
            for (off, ch) in self.rope.chars_at(idx).enumerate() {
                let i = idx + off;
                if i >= end {
                    break;
                }
                if ch == open {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
            }
        } else {
            let stop = idx.saturating_sub(limit);
            let mut i = idx;
            loop {
                let ch = self.ch(i);
                if ch == close {
                    depth += 1;
                } else if ch == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                if i == stop {
                    break;
                }
                i -= 1;
            }
        }
        None
    }

    /// The word under the cursor (or the next one on the line), as used by
    /// `*` and `#`. Returns its start column and text.
    pub fn word_at(&self, p: Pos) -> Option<(usize, String)> {
        let chars: Vec<char> = self.line_string(p.line).chars().collect();
        let mut s = p.col.min(chars.len());
        while s < chars.len() && class(chars[s], false) != 1 {
            s += 1;
        }
        if s >= chars.len() {
            return None;
        }
        while s > 0 && class(chars[s - 1], false) == 1 {
            s -= 1;
        }
        let mut e = s;
        while e < chars.len() && class(chars[e], false) == 1 {
            e += 1;
        }
        Some((s, chars[s..e].iter().collect()))
    }

    /// Resolve a text object at `cur` to a char range (end exclusive) and
    /// whether it covers whole lines.
    pub fn text_object(&self, obj: TextObj, around: bool, cur: Pos) -> Option<(usize, usize, bool)> {
        match obj {
            TextObj::Word { big } => self.obj_word(big, around, cur),
            TextObj::Paragraph => self.obj_paragraph(around, cur),
            TextObj::Pair(open, close) => self.obj_pair(open, close, around, cur),
            TextObj::Quote(q) => self.obj_quote(q, around, cur),
        }
    }

    fn obj_word(&self, big: bool, around: bool, cur: Pos) -> Option<(usize, usize, bool)> {
        let chars: Vec<char> = self.line_string(cur.line).chars().collect();
        if chars.is_empty() {
            return None;
        }
        let col = cur.col.min(chars.len() - 1);
        let run = |from: usize| {
            let c = class(chars[from], big);
            let mut e = from;
            while e < chars.len() && class(chars[e], big) == c {
                e += 1;
            }
            e
        };
        let c = class(chars[col], big);
        let mut s = col;
        while s > 0 && class(chars[s - 1], big) == c {
            s -= 1;
        }
        let mut e = run(col);
        if around {
            if c == 0 {
                if e < chars.len() {
                    e = run(e);
                }
            } else if e < chars.len() && class(chars[e], big) == 0 {
                e = run(e);
            } else {
                while s > 0 && class(chars[s - 1], big) == 0 {
                    s -= 1;
                }
            }
        }
        let base = self.line_start(cur.line);
        Some((base + s, base + e, false))
    }

    fn obj_paragraph(&self, around: bool, cur: Pos) -> Option<(usize, usize, bool)> {
        let last = self.last_line();
        let blank = |l: usize| self.line_len(l) == 0;
        let kind = blank(cur.line);
        let mut l1 = cur.line;
        while l1 > 0 && blank(l1 - 1) == kind {
            l1 -= 1;
        }
        let mut l2 = cur.line;
        while l2 < last && blank(l2 + 1) == kind {
            l2 += 1;
        }
        if around {
            if l2 < last {
                let next = blank(l2 + 1);
                while l2 < last && blank(l2 + 1) == next {
                    l2 += 1;
                }
            } else if !kind {
                while l1 > 0 && blank(l1 - 1) {
                    l1 -= 1;
                }
            }
        }
        Some((self.line_start(l1), self.line_start(l2 + 1), true))
    }

    fn obj_pair(&self, open: char, close: char, around: bool, cur: Pos) -> Option<(usize, usize, bool)> {
        let idx = self.idx(cur).min(self.len() - 1);
        // Walk back to the unmatched opening bracket.
        let mut depth = 0usize;
        let mut i = idx;
        let start = loop {
            let c = self.ch(i);
            if c == close && i != idx {
                depth += 1;
            } else if c == open {
                if depth == 0 {
                    break i;
                }
                depth -= 1;
            }
            if i == 0 {
                return None;
            }
            i -= 1;
        };
        // Walk forward to its partner.
        let mut depth = 0usize;
        let mut end = None;
        for (off, c) in self.rope.chars_at(start).enumerate() {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + off);
                    break;
                }
            }
        }
        let end = end?;
        if around {
            return Some((start, end + 1, false));
        }
        // Inner: when the brackets sit on their own lines, cover exactly
        // the lines between them.
        let mut s = start + 1;
        let mut e = end;
        let mut linewise = false;
        if self.ch(s) == '\n' && s < e {
            let close_pos = self.pos(end);
            let line_start = self.line_start(close_pos.line);
            let only_ws = (line_start..end).all(|j| self.ch(j).is_whitespace());
            if only_ws {
                s += 1;
                e = line_start;
                linewise = e > s;
                if e < s {
                    e = s;
                }
            }
        }
        Some((s, e, linewise))
    }

    fn obj_quote(&self, q: char, around: bool, cur: Pos) -> Option<(usize, usize, bool)> {
        let chars: Vec<char> = self.line_string(cur.line).chars().collect();
        let mut quotes = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '\\' {
                i += 2;
                continue;
            }
            if chars[i] == q {
                quotes.push(i);
            }
            i += 1;
        }
        let pair = quotes
            .chunks_exact(2)
            .find(|p| p[0] <= cur.col && cur.col <= p[1])
            .or_else(|| quotes.chunks_exact(2).find(|p| p[0] > cur.col))?;
        let (q0, q1) = (pair[0], pair[1]);
        let base = self.line_start(cur.line);
        if !around {
            return Some((base + q0 + 1, base + q1, false));
        }
        let mut s = q0;
        let mut e = q1 + 1;
        if e < chars.len() && chars[e].is_whitespace() {
            while e < chars.len() && chars[e].is_whitespace() {
                e += 1;
            }
        } else {
            while s > 0 && chars[s - 1].is_whitespace() {
                s -= 1;
            }
        }
        Some((base + s, base + e, false))
    }
}
