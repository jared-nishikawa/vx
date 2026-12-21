//! Search patterns. Patterns are written in vim's default syntax and
//! translated to the `regex` crate's; `\v` at the start passes the rest
//! through untouched.

use crate::buffer::{Buffer, Pos};
use regex::{Regex, RegexBuilder};

#[derive(Default)]
pub struct Search {
    pub pattern: String,
    pub regex: Option<Regex>,
    pub fwd: bool,
    /// Whether matches are highlighted.
    pub hl: bool,
    /// Pattern being typed, for incremental search.
    pub preview: Option<Regex>,
}

impl Search {
    pub fn set(&mut self, pattern: String, regex: Regex, fwd: bool) {
        self.pattern = pattern;
        self.regex = Some(regex);
        self.fwd = fwd;
        self.hl = true;
    }

    /// The pattern to highlight right now, if any.
    pub fn visible(&self) -> Option<&Regex> {
        self.preview.as_ref().or(if self.hl { self.regex.as_ref() } else { None })
    }
}

/// Compile a vim-style pattern. Searches ignore case unless the pattern
/// contains `\C`. A pattern that is not a valid regex is matched literally.
pub fn compile(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() {
        return None;
    }
    let mut ignore_case = true;
    let mut p = pattern.to_string();
    if p.contains("\\C") {
        p = p.replace("\\C", "");
        ignore_case = false;
    }
    p = p.replace("\\c", "");
    let translated = match p.strip_prefix("\\v") {
        Some(rest) => rest.to_string(),
        None => translate(&p),
    };
    let build = |s: &str| RegexBuilder::new(s).case_insensitive(ignore_case).build();
    build(&translated).or_else(|_| build(&regex::escape(&p))).ok()
}

fn translate(p: &str) -> String {
    let mut out = String::new();
    let mut it = p.chars().peekable();
    let mut in_class = false;
    while let Some(c) = it.next() {
        if in_class {
            out.push(c);
            if c == ']' {
                in_class = false;
            } else if c == '\\'
                && let Some(n) = it.next() {
                    out.push(n);
                }
            continue;
        }
        match c {
            '\\' => match it.next() {
                Some(n @ ('(' | ')' | '|' | '+')) => out.push(n),
                Some('?') | Some('=') => out.push('?'),
                Some('<') | Some('>') => out.push_str("\\b"),
                Some('{') => {
                    // \{n,m} or \{n,m\}
                    out.push('{');
                    for n in it.by_ref() {
                        if n == '\\' {
                            continue;
                        }
                        out.push(n);
                        if n == '}' {
                            break;
                        }
                    }
                }
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push_str("\\\\"),
            },
            '(' | ')' | '|' | '+' | '?' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '[' => {
                in_class = true;
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Translate a vim substitution string (`&`, `\1`, `\r`) for the `regex`
/// crate.
pub fn translate_replacement(rep: &str) -> String {
    let mut out = String::new();
    let mut it = rep.chars();
    while let Some(c) = it.next() {
        match c {
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            '\\' => match it.next() {
                Some(d) if d.is_ascii_digit() => out.push_str(&format!("${{{d}}}")),
                Some('r') | Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(n) => out.push(n),
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

fn char_col(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

impl Buffer {
    /// Next match start after (or before) `from`, wrapping around the
    /// buffer.
    pub fn find(&self, re: &Regex, from: Pos, fwd: bool) -> Option<Pos> {
        let n = self.lines();
        for k in 0..=n {
            let line = if fwd { (from.line + k) % n } else { (from.line + n - k % n) % n };
            let s = self.line_string(line);
            let cols = re.find_iter(&s).map(|m| char_col(&s, m.start()));
            let hit = if fwd {
                let mut cols = cols;
                match k {
                    0 => cols.find(|&c| c > from.col),
                    k if k == n => cols.find(|&c| c <= from.col),
                    _ => cols.next(),
                }
            } else {
                match k {
                    0 => cols.filter(|&c| c < from.col).last(),
                    k if k == n => cols.filter(|&c| c >= from.col).last(),
                    _ => cols.last(),
                }
            };
            if let Some(col) = hit {
                // A match on a line's newline is not a place the cursor can be.
                if col < s.chars().count() || s.is_empty() {
                    return Some(Pos::new(line, col));
                }
            }
        }
        None
    }
}
