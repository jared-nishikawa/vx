//! The fuzzy finder: a popup that narrows a list as you type. It lists
//! project files or open buffers now; project grep will reuse it.

use crate::editor::Editor;
use crate::key::Key;
use crate::layout::{Dir, Rect};
use crate::buffer::Pos;
use crate::editor::Event;
use crate::panel::Place;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;

/// Files beyond this many are not listed.
const MAX_FILES: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Files,
    Buffers,
    /// Search file contents; the query is a pattern, not a filter.
    Grep,
}

/// One matching line found by grep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Path relative to the project root.
    pub file: String,
    /// Zero-based line and char column of the match.
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// Results from the search thread.
#[derive(Clone, Debug)]
pub struct GrepMsg {
    pub generation: u64,
    /// Each hit with the char range of the match inside its text.
    pub hits: Vec<(Hit, usize, usize)>,
    pub done: bool,
    pub capped: bool,
}

/// State of a grep popup.
pub struct Grep {
    files: Arc<Vec<String>>,
    /// The generation still wanted; search threads for older ones stop.
    live: Arc<AtomicU64>,
    pub generation: u64,
    pub hits: Vec<Hit>,
    pub searching: bool,
    pub capped: bool,
}

impl Drop for Grep {
    fn drop(&mut self) {
        self.live.store(u64::MAX, Ordering::Relaxed);
    }
}

/// Grep stops after this many matching lines.
const MAX_HITS: usize = 5000;
/// Files larger than this are not searched.
const MAX_GREP_FILE: u64 = 4 * 1024 * 1024;

/// Search `files` for `re`, sending hits in batches. Stops early when
/// `live` moves on from `generation`.
fn grep_files(root: PathBuf, files: Arc<Vec<String>>, re: regex::Regex, generation: u64, live: Arc<AtomicU64>, tx: Sender<Event>) {
    let mut total = 0;
    let mut batch = Vec::new();
    let send = |hits: Vec<(Hit, usize, usize)>, done: bool, capped: bool| {
        tx.send(Event::Grep(GrepMsg { generation, hits, done, capped })).is_ok()
    };
    for file in files.iter() {
        if live.load(Ordering::Relaxed) != generation {
            return;
        }
        let path = root.join(file);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_GREP_FILE) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        // A NUL byte early on means a binary file.
        if bytes.iter().take(8192).any(|&b| b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (line, content) in text.lines().enumerate() {
            let Some(m) = re.find(content) else { continue };
            // Show the line without its indentation, and not all of a
            // very long one.
            let indent = content.len() - content.trim_start().len();
            let shown: String = content[indent..].chars().take(300).collect();
            let col = content[..m.start()].chars().count();
            let start = content[indent.min(m.start())..m.start()].chars().count();
            let len = content[m.start()..m.end()].chars().count().max(1);
            batch.push((Hit { file: file.clone(), line, col, text: shown }, start, start + len));
            total += 1;
            if total >= MAX_HITS {
                send(batch, true, true);
                return;
            }
        }
        if batch.len() >= 200 && !send(std::mem::take(&mut batch), false, false) {
            return;
        }
    }
    send(batch, true, false);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Index into `Picker::items`.
    pub item: usize,
    pub score: i32,
    /// Char positions in the item that matched the query.
    pub positions: Vec<usize>,
}

pub struct Picker {
    pub kind: PickKind,
    pub root: PathBuf,
    pub query: String,
    pub items: Vec<String>,
    pub matches: Vec<Match>,
    pub sel: usize,
    pub top: usize,
    pub grep: Option<Grep>,
}

const MATCH: i32 = 16;
const CONSECUTIVE: i32 = 24;
const AFTER_SLASH: i32 = 22;
const AFTER_SEPARATOR: i32 = 18;
const CAMEL: i32 = 14;
const GAP: i32 = -1;
const NONE: i32 = i32::MIN / 2;

/// Score `cand` against one query term. Every query char must appear in
/// order; matches at the start of path components and words, and runs of
/// consecutive chars, score higher. Returns the score and matched
/// positions.
pub fn fuzzy(query: &[char], cand: &[char], ignore_case: bool) -> Option<(i32, Vec<usize>)> {
    let (m, n) = (query.len(), cand.len());
    if m == 0 {
        return Some((0, Vec::new()));
    }
    if m > n {
        return None;
    }
    let same = |q: char, c: char| if ignore_case { c.to_lowercase().eq(q.to_lowercase()) } else { q == c };
    // Cheap rejection before the table is built.
    let mut qi = 0;
    for &c in cand {
        if qi < m && same(query[qi], c) {
            qi += 1;
        }
    }
    if qi < m {
        return None;
    }
    let bonus = |j: usize| -> i32 {
        if j == 0 {
            return AFTER_SLASH;
        }
        let (prev, c) = (cand[j - 1], cand[j]);
        match prev {
            '/' => AFTER_SLASH,
            '_' | '-' | '.' | ' ' => AFTER_SEPARATOR,
            p if p.is_lowercase() && c.is_uppercase() => CAMEL,
            _ => 0,
        }
    };
    // ending[i][j]: best score with query[i] matched at cand[j].
    // best[i][j]: best score for query[..=i] within cand[..=j].
    let mut ending = vec![vec![NONE; n]; m];
    let mut best = vec![vec![NONE; n]; m];
    for i in 0..m {
        for j in i..n {
            let before = if j > 0 { best[i][j - 1] } else { NONE };
            if same(query[i], cand[j]) {
                let s = if i == 0 {
                    MATCH + bonus(j) + GAP * (j as i32).min(8)
                } else {
                    let after_gap = best[i - 1][j - 1] + MATCH + bonus(j);
                    let run = ending[i - 1][j - 1] + MATCH + CONSECUTIVE.max(bonus(j));
                    after_gap.max(run)
                };
                ending[i][j] = s;
                best[i][j] = s.max(before + GAP);
            } else {
                best[i][j] = before + GAP;
            }
        }
    }
    let score = best[m - 1][n - 1];
    if score <= NONE / 2 {
        return None;
    }
    // Walk back through the table to recover where each char matched.
    let mut positions = vec![0; m];
    let mut j = n - 1;
    let mut in_run = false;
    for i in (0..m).rev() {
        if !in_run {
            while ending[i][j] <= NONE / 2 || ending[i][j] != best[i][j] {
                j -= 1;
            }
        }
        positions[i] = j;
        if i > 0 {
            // Stay on the previous char when the score came from a run.
            let prev = ending[i - 1][j - 1];
            in_run = prev > NONE / 2 && prev + MATCH + CONSECUTIVE.max(bonus(j)) == ending[i][j];
            j -= 1;
        }
    }
    Some((score, positions))
}

impl Picker {
    pub fn new(kind: PickKind, root: PathBuf, items: Vec<String>) -> Picker {
        let mut p = Picker { kind, root, query: String::new(), items, matches: Vec::new(), sel: 0, top: 0, grep: None };
        p.filter();
        p
    }

    /// Recompute the matches for the current query. Terms separated by
    /// spaces must all match; an uppercase letter makes a term
    /// case-sensitive.
    pub fn filter(&mut self) {
        let terms: Vec<(Vec<char>, bool)> = self
            .query
            .split_whitespace()
            .map(|t| (t.chars().collect(), !t.chars().any(|c| c.is_uppercase())))
            .collect();
        let mut matches: Vec<Match> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(item, text)| {
                let cand: Vec<char> = text.chars().collect();
                let mut score = 0;
                let mut positions = Vec::new();
                for (term, ignore_case) in &terms {
                    let (s, p) = fuzzy(term, &cand, *ignore_case)?;
                    score += s;
                    positions.extend(p);
                }
                // Among equal matches the shorter path wins.
                Some(Match { item, score: score * 4 - (cand.len() as i32).min(200) / 8, positions })
            })
            .collect();
        if !terms.is_empty() {
            matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.item.cmp(&b.item)));
        }
        self.matches = matches;
        self.sel = 0;
        self.top = 0;
    }

    #[cfg(test)]
    pub fn selected(&self) -> Option<&str> {
        self.matches.get(self.sel).map(|m| self.items[m.item].as_str())
    }

    fn step(&mut self, forward: bool, rows: usize) {
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        self.sel = if forward { (self.sel + 1) % n } else { (self.sel + n - 1) % n };
        if self.sel < self.top {
            self.top = self.sel;
        } else if self.sel >= self.top + rows {
            self.top = self.sel + 1 - rows;
        }
    }
}

/// Every file under `root` that git would not ignore, as paths relative
/// to it. Works outside a repository too, using any `.gitignore` found.
pub fn project_files(root: &Path) -> Vec<String> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    let mut files: Vec<String> = walk
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| !t.is_dir()))
        .filter_map(|e| Some(e.path().strip_prefix(root).ok()?.to_str()?.to_string()))
        .take(MAX_FILES)
        .collect();
    files.sort();
    files
}

/// Where the popup sits for a given screen size.
pub fn popup_rect(size: (u16, u16)) -> Rect {
    let (w, h) = size;
    let pw = w.saturating_sub(8).clamp(20.min(w), 100);
    let ph = h.saturating_sub(4).clamp(4.min(h), 22);
    Rect { x: (w - pw) / 2, y: (h - ph) / 2, w: pw, h: ph }
}

impl Editor {
    pub fn open_picker(&mut self, kind: PickKind) {
        let root = std::env::current_dir().unwrap_or_default();
        self.open_picker_in(kind, root);
    }

    pub fn open_picker_in(&mut self, kind: PickKind, root: PathBuf) {
        let items = match kind {
            PickKind::Files => project_files(&root),
            PickKind::Buffers => self.bufs.iter().map(|b| b.name()).collect(),
            PickKind::Grep => Vec::new(),
        };
        let mut picker = Picker::new(kind, root, items);
        match kind {
            // Start on the buffer you came from, so one step reaches its
            // neighbour.
            PickKind::Buffers => picker.sel = self.win().buf,
            PickKind::Grep => {
                picker.grep = Some(Grep {
                    files: Arc::new(project_files(&picker.root)),
                    live: Arc::new(AtomicU64::new(0)),
                    generation: 0,
                    hits: Vec::new(),
                    searching: false,
                    capped: false,
                });
            }
            PickKind::Files => {}
        }
        self.picker = Some(picker);
    }

    /// Open the grep popup with a pattern already typed.
    pub fn open_grep(&mut self, pattern: &str) {
        self.open_picker(PickKind::Grep);
        if let Some(p) = &mut self.picker {
            p.query = pattern.to_string();
        }
        self.query_changed();
    }

    /// Rows of results the popup shows.
    fn picker_rows(&self) -> usize {
        (popup_rect(self.size).h as usize).saturating_sub(4).max(1)
    }

    pub fn picker_key(&mut self, k: Key) {
        let rows = self.picker_rows();
        let Some(p) = &mut self.picker else { return };
        match k {
            Key::Esc | Key::Ctrl('c') => self.picker = None,
            Key::Enter => self.picker_accept(None),
            Key::Ctrl('v') => self.picker_accept(Some(Dir::Row)),
            Key::Ctrl('s') | Key::Ctrl('x') => self.picker_accept(Some(Dir::Column)),
            Key::Ctrl('n') | Key::Ctrl('j') | Key::Down | Key::Tab => p.step(true, rows),
            Key::Ctrl('p') | Key::Ctrl('k') | Key::Up | Key::BackTab => p.step(false, rows),
            Key::Backspace => {
                p.query.pop();
                self.query_changed();
            }
            Key::Ctrl('u') => {
                p.query.clear();
                self.query_changed();
            }
            Key::Ctrl('w') => {
                let cut = p.query.trim_end().rfind(' ').map_or(0, |i| i + 1);
                p.query.truncate(cut);
                self.query_changed();
            }
            Key::Char(c) => {
                p.query.push(c);
                self.query_changed();
            }
            _ => {}
        }
    }

    pub fn picker_paste(&mut self, text: &str) {
        if let Some(p) = &mut self.picker {
            p.query.push_str(text.lines().next().unwrap_or(""));
        }
        self.query_changed();
    }

    /// The query was edited: filter the list again, or for grep start a
    /// fresh search in the background.
    fn query_changed(&mut self) {
        let Some(p) = &mut self.picker else { return };
        let Some(g) = &mut p.grep else { return p.filter() };
        self.job_seq += 1;
        g.generation = self.job_seq;
        g.live.store(g.generation, Ordering::Relaxed);
        g.hits.clear();
        g.capped = false;
        g.searching = false;
        p.items.clear();
        p.matches.clear();
        p.sel = 0;
        p.top = 0;
        // One letter matches nearly every line; wait for a second.
        if p.query.chars().count() < 2 {
            return;
        }
        let (Some(re), Some(tx)) = (crate::search::compile(&p.query), self.events.clone()) else { return };
        g.searching = true;
        let (root, files, generation, live) = (p.root.clone(), g.files.clone(), g.generation, g.live.clone());
        std::thread::spawn(move || grep_files(root, files, re, generation, live, tx));
    }

    pub fn grep_event(&mut self, msg: GrepMsg) {
        let Some(p) = &mut self.picker else { return };
        let Some(g) = &mut p.grep else { return };
        if msg.generation != g.generation {
            return;
        }
        for (hit, start, end) in msg.hits {
            let prefix = format!("{}:{}: ", hit.file, hit.line + 1);
            let offset = prefix.chars().count();
            p.matches.push(Match { item: p.items.len(), score: 0, positions: (offset + start..offset + end).collect() });
            p.items.push(format!("{prefix}{}", hit.text));
            g.hits.push(hit);
        }
        if msg.done {
            g.searching = false;
            g.capped = msg.capped;
        }
    }

    /// Open the selection, in a new split if asked.
    fn picker_accept(&mut self, split: Option<Dir>) {
        let Some(mut p) = self.picker.take() else { return };
        let Some(m) = p.matches.get(p.sel) else { return };
        let item = m.item;
        if let Some(dir) = split {
            self.split(dir);
        }
        match p.kind {
            PickKind::Files => self.open(&p.root.join(&p.items[item])),
            PickKind::Buffers => {
                self.tree_focus = false;
                self.switch_to(item);
            }
            PickKind::Grep => {
                // Every hit goes on the jump list, starting from this one.
                let Some(g) = p.grep.take() else { return };
                let root = std::path::absolute(&p.root).unwrap_or(p.root.clone());
                self.places = g
                    .hits
                    .iter()
                    .map(|h| Place { path: root.join(&h.file), line: h.line, col: h.col, text: h.text.clone() })
                    .collect();
                let place = self.places[item].clone();
                self.open(&place.path);
                if self.buf().path.as_deref() == Some(place.path.as_path()) {
                    self.place_at = Some(item);
                    self.set_cur(Pos::new(place.line, place.col));
                    self.info(format!("[{}/{}] {}", item + 1, self.places.len(), place.text));
                }
            }
        }
    }
}
