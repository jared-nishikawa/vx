//! The file tree: a panel on the left, driven by the same keys as a
//! buffer where that makes sense.

use crate::editor::Editor;
use crate::key::Key;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Names never shown, carried over from the vimrc's NERDTreeIgnore.
fn ignored(name: &str) -> bool {
    name == ".git" || name == "__pycache__" || name == "node_modules" || name.ends_with(".pyc")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub dir: bool,
    /// The `.. (up a dir)` row at the top, which stands for the root's
    /// parent.
    pub up: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// Holds the selection to return to on cancel.
    Search(usize),
    /// Holds the directory the new entry goes in.
    Create(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Prompt {
    pub kind: PromptKind,
    pub label: String,
    pub text: String,
}

pub struct Tree {
    pub root: PathBuf,
    pub items: Vec<Item>,
    pub sel: usize,
    pub top: usize,
    expanded: HashSet<PathBuf>,
    pub show_hidden: bool,
    /// Git status letter by absolute path.
    git: HashMap<PathBuf, char>,
    pub prompt: Option<Prompt>,
    pending: Option<Key>,
    last_search: String,
}

impl Tree {
    pub fn new(root: PathBuf) -> Tree {
        let mut t = Tree {
            root,
            items: Vec::new(),
            sel: 0,
            top: 0,
            expanded: HashSet::new(),
            show_hidden: false,
            git: HashMap::new(),
            prompt: None,
            pending: None,
            last_search: String::new(),
        };
        t.rebuild();
        t.refresh_git();
        // Start on the first real entry, not on the way out.
        t.sel = t.first();
        t
    }

    /// Re-read the visible directories, keeping the selection on the same
    /// path where possible.
    pub fn rebuild(&mut self) {
        let selected = self.items.get(self.sel).filter(|i| !i.up).map(|i| i.path.clone());
        self.items.clear();
        let root = self.root.clone();
        if let Some(parent) = root.parent() {
            self.items.push(Item { path: parent.to_path_buf(), name: ".. (up a dir)".into(), depth: 0, dir: true, up: true });
        }
        self.walk(&root, 0);
        if let Some(i) = selected.and_then(|p| self.items.iter().position(|it| !it.up && it.path == p)) {
            self.sel = i;
        }
        self.sel = self.sel.min(self.items.len().saturating_sub(1));
    }

    fn walk(&mut self, dir: &Path, depth: usize) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut found: Vec<Item> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_string();
                if ignored(&name) || (!self.show_hidden && name.starts_with('.')) {
                    return None;
                }
                let path = e.path();
                Some(Item { dir: path.is_dir(), path, name, depth, up: false })
            })
            .collect();
        found.sort_by_key(|i| (!i.dir, i.name.to_lowercase()));
        for item in found {
            let open = item.dir && self.expanded.contains(&item.path);
            let path = item.path.clone();
            self.items.push(item);
            if open {
                self.walk(&path, depth + 1);
            }
        }
    }

    /// Index of the first entry below the `..` row.
    pub fn first(&self) -> usize {
        usize::from(self.items.len() > 1 && self.items[0].up)
    }

    /// Show the parent directory instead, with the old root open in it
    /// and selected.
    pub fn go_up(&mut self) {
        let Some(parent) = self.root.parent().map(Path::to_path_buf) else { return };
        let old = std::mem::replace(&mut self.root, parent);
        self.expanded.insert(old.clone());
        self.rebuild();
        if let Some(i) = self.items.iter().position(|it| !it.up && it.path == old) {
            self.sel = i;
        }
        self.top = 0;
        self.refresh_git();
    }

    /// Make a directory the tree's root.
    pub fn go_into(&mut self, dir: PathBuf) {
        self.root = dir;
        self.rebuild();
        self.sel = self.first();
        self.top = 0;
        self.refresh_git();
    }

    /// Ask git which files are changed, untracked or ignored. Quietly
    /// does nothing outside a repository.
    pub fn refresh_git(&mut self) {
        self.git.clear();
        let git = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(&self.root).args(args).stderr(Stdio::null()).output().ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let Some(top) = git(&["rev-parse", "--show-toplevel"]) else { return };
        let top = PathBuf::from(top.trim_end());
        let Some(status) = git(&["status", "--porcelain=v1", "-z", "--ignored"]) else { return };
        let mut map = HashMap::new();
        let mut entries = status.split('\0');
        while let Some(entry) = entries.next() {
            let Some((xy, path)) = entry.split_at_checked(3) else { continue };
            let (x, y) = (xy.as_bytes()[0] as char, xy.as_bytes()[1] as char);
            if x == 'R' || x == 'C' {
                // The next field is the path it was renamed from.
                entries.next();
            }
            let letter = match (x, y) {
                ('!', _) => '!',
                ('?', _) => '?',
                ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => 'U',
                ('D', _) | (_, 'D') => 'D',
                ('A', _) => 'A',
                ('R', _) => 'R',
                _ => 'M',
            };
            let abs = top.join(path.trim_end_matches('/'));
            if letter != '!' {
                // Directories above a change get a marker of their own.
                for dir in abs.ancestors().skip(1).take_while(|d| *d != top) {
                    map.entry(dir.to_path_buf()).or_insert('•');
                }
            }
            map.insert(abs, letter);
        }
        self.git = map;
    }

    /// Git status letter for a path. Anything inside an untracked or
    /// ignored directory inherits that status.
    pub fn status(&self, path: &Path) -> Option<char> {
        if let Some(c) = self.git.get(path) {
            return Some(*c);
        }
        path.ancestors().skip(1).find_map(|d| self.git.get(d).copied().filter(|c| matches!(c, '!' | '?')))
    }

    /// Expand down to `path` and select it.
    pub fn reveal(&mut self, path: &Path) {
        if !path.starts_with(&self.root) {
            return;
        }
        for dir in path.ancestors().skip(1).take_while(|d| *d != self.root) {
            self.expanded.insert(dir.to_path_buf());
        }
        self.rebuild();
        if let Some(i) = self.items.iter().position(|it| !it.up && it.path == path) {
            self.sel = i;
        }
    }

    pub fn scroll(&mut self, rows: usize) {
        if self.sel < self.top {
            self.top = self.sel;
        } else if rows > 0 && self.sel >= self.top + rows {
            self.top = self.sel + 1 - rows;
        }
    }

    pub fn selected(&self) -> Option<&Item> {
        self.items.get(self.sel)
    }

    pub fn is_expanded(&self, path: &Path) -> bool {
        self.expanded.contains(path)
    }

    /// Path shown to the user: relative to the tree's root.
    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root).unwrap_or(path).display().to_string()
    }

    /// Select the next item whose name contains `text`, searching from
    /// `from` and wrapping.
    fn find(&mut self, text: &str, from: usize, forward: bool, include_from: bool) -> bool {
        let n = self.items.len();
        if n == 0 || text.is_empty() {
            return false;
        }
        let needle = text.to_lowercase();
        let start = usize::from(!include_from);
        for k in start..=n {
            let i = if forward { (from + k) % n } else { (from + n - k % n) % n };
            if !self.items[i].up && self.items[i].name.to_lowercase().contains(&needle) {
                self.sel = i;
                return true;
            }
        }
        false
    }

    /// The directory a new entry made at the selection belongs in.
    fn target_dir(&self) -> PathBuf {
        match self.selected() {
            Some(it) if it.up => self.root.clone(),
            Some(it) if it.dir => it.path.clone(),
            Some(it) => it.path.parent().unwrap_or(&self.root).to_path_buf(),
            None => self.root.clone(),
        }
    }
}

impl Editor {
    /// `<leader>t`: open the tree on the working directory, or close it.
    pub fn toggle_tree(&mut self) {
        if self.tree.is_some() {
            self.tree = None;
            self.tree_focus = false;
            self.relayout();
            return;
        }
        match std::env::current_dir() {
            Ok(dir) => self.open_tree(dir),
            Err(e) => self.error(format!("Cannot read the working directory: {e}")),
        }
    }

    pub fn open_tree(&mut self, root: PathBuf) {
        let mut tree = Tree::new(root);
        if let Some(path) = self.buf().path.clone() {
            tree.reveal(&path);
        }
        self.tree = Some(tree);
        self.tree_focus = true;
        self.relayout();
    }

    /// Re-read the tree after something on disk may have changed.
    pub fn refresh_tree(&mut self) {
        if let Some(t) = &mut self.tree {
            t.rebuild();
            t.refresh_git();
        }
    }

    pub fn tree_key(&mut self, k: Key) {
        let rows = (self.tree_rect.h as usize).max(1);
        let Some(tree) = &mut self.tree else { return };
        if tree.prompt.is_some() {
            return self.tree_prompt_key(k);
        }
        let last = tree.items.len().saturating_sub(1);
        if let Some(prev) = tree.pending.take() {
            match (prev, k) {
                (Key::Char('g'), Key::Char('g')) => tree.sel = tree.first(),
                (Key::Char(' '), Key::Char('t')) => self.toggle_tree(),
                (Key::Char(' '), Key::Char('c')) => self.cycle_focus(true),
                (Key::Char(' '), Key::Char('o')) => self.show_output(),
                (Key::Char(' '), Key::Char('r')) => self.save_and_rerun(),
                (Key::Char(' '), Key::Char('j')) => self.jump(true),
                (Key::Char(' '), Key::Char('k')) => self.jump(false),
                (Key::Char(' '), Key::Char('f')) => self.open_picker(crate::picker::PickKind::Files),
                (Key::Char(' '), Key::Char('g')) => self.open_picker(crate::picker::PickKind::Grep),
                (Key::Char(' '), Key::Char('b')) => self.open_picker(crate::picker::PickKind::Buffers),
                (Key::Ctrl('w'), k) => self.win_cmd(k),
                _ => {}
            }
            return;
        }
        match k {
            Key::Char('j') | Key::Ctrl('n') => tree.sel = (tree.sel + 1).min(last),
            Key::Char('k') | Key::Ctrl('p') => tree.sel = tree.sel.saturating_sub(1),
            Key::Char('G') => tree.sel = last,
            Key::Ctrl('d') => tree.sel = (tree.sel + rows / 2).min(last),
            Key::Ctrl('u') => tree.sel = tree.sel.saturating_sub(rows / 2),
            Key::Char('g') | Key::Char(' ') | Key::Ctrl('w') => tree.pending = Some(k),
            Key::Enter | Key::Char('l') | Key::Char('o') => {
                let Some(item) = tree.selected().cloned() else { return };
                if item.up {
                    tree.go_up();
                } else if item.dir {
                    if !tree.expanded.remove(&item.path) {
                        tree.expanded.insert(item.path);
                    }
                    tree.rebuild();
                } else {
                    self.open(&item.path);
                }
            }
            Key::Char('>') => self.resize_tree(true),
            Key::Char('<') => self.resize_tree(false),
            Key::Char('u') => tree.go_up(),
            Key::Char('C') => {
                if let Some(item) = tree.selected().filter(|i| i.dir && !i.up).cloned() {
                    tree.go_into(item.path);
                }
            }
            Key::Char('h') => {
                let Some(item) = tree.selected().filter(|i| !i.up).cloned() else { return };
                if item.dir && tree.expanded.remove(&item.path) {
                    tree.rebuild();
                } else if let Some(parent) = item.path.parent()
                    && let Some(i) = tree.items.iter().position(|it| !it.up && it.path == parent)
                {
                    tree.sel = i;
                }
            }
            Key::Char('/') => {
                tree.prompt = Some(Prompt { kind: PromptKind::Search(tree.sel), label: "/".into(), text: String::new() });
            }
            Key::Char('n') | Key::Char('N') => {
                let text = tree.last_search.clone();
                let from = tree.sel;
                tree.find(&text, from, k == Key::Char('n'), false);
            }
            Key::Char('a') => {
                let dir = tree.target_dir();
                let shown = tree.relative(&dir);
                let label = if shown.is_empty() { "New file (end with / for a directory): ".to_string() } else { format!("New file in {shown}/ (end with / for a directory): ") };
                tree.prompt = Some(Prompt { kind: PromptKind::Create(dir), label, text: String::new() });
            }
            Key::Char('r') => {
                let Some(item) = tree.selected().filter(|i| !i.up).cloned() else { return };
                let text = tree.relative(&item.path);
                tree.prompt = Some(Prompt { kind: PromptKind::Rename(item.path), label: "Rename to: ".into(), text });
            }
            Key::Char('d') => {
                let Some(item) = tree.selected().filter(|i| !i.up).cloned() else { return };
                let shown = tree.relative(&item.path);
                let full = item.dir && fs::read_dir(&item.path).is_ok_and(|mut d| d.next().is_some());
                let label = if full {
                    format!("Delete {shown}/ and everything in it? Type yes: ")
                } else {
                    format!("Delete {shown}? (y/n): ")
                };
                tree.prompt = Some(Prompt { kind: PromptKind::Delete(item.path), label, text: String::new() });
            }
            Key::Char('R') => self.refresh_tree(),
            Key::Char('.') => {
                tree.show_hidden = !tree.show_hidden;
                tree.rebuild();
            }
            Key::Char('q') => self.toggle_tree(),
            Key::Char(':') => self.open_cmdline(':', ""),
            Key::Char('!') => self.open_cmdline('!', ""),
            _ => {}
        }
    }

    fn tree_prompt_key(&mut self, k: Key) {
        let Some(tree) = &mut self.tree else { return };
        let Some(prompt) = &mut tree.prompt else { return };
        let searching = matches!(prompt.kind, PromptKind::Search(_));
        match k {
            Key::Enter => return self.tree_prompt_commit(),
            Key::Char(c) => prompt.text.push(c),
            Key::Backspace if !prompt.text.is_empty() => {
                prompt.text.pop();
            }
            Key::Ctrl('u') => prompt.text.clear(),
            Key::Esc | Key::Ctrl('c') | Key::Backspace => {
                if let PromptKind::Search(origin) = prompt.kind {
                    tree.sel = origin;
                }
                tree.prompt = None;
                return;
            }
            _ => return,
        }
        if let (true, PromptKind::Search(origin)) = (searching, prompt.kind.clone()) {
            let text = prompt.text.clone();
            if !tree.find(&text, origin, true, true) {
                tree.sel = origin;
            }
        }
    }

    fn tree_prompt_commit(&mut self) {
        let Some(tree) = &mut self.tree else { return };
        let Some(prompt) = tree.prompt.take() else { return };
        let text = prompt.text.trim().to_string();
        let result: Result<Option<String>, String> = match prompt.kind {
            PromptKind::Search(_) => {
                tree.last_search = text;
                Ok(None)
            }
            _ if text.is_empty() => Ok(None),
            PromptKind::Create(dir) => create(tree, &dir, &text),
            PromptKind::Rename(from) => {
                let to = tree.root.join(&text);
                let renamed = rename(tree, &from, &to);
                if renamed.is_ok() {
                    // Open buffers follow the file to its new name.
                    for b in &mut self.bufs {
                        if let Some(p) = &b.path
                            && let Ok(rest) = p.strip_prefix(&from)
                        {
                            b.path = Some(if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) });
                        }
                    }
                }
                renamed
            }
            PromptKind::Delete(path) => delete(tree, &path, &text),
        };
        match result {
            Ok(Some(msg)) => {
                tree.refresh_git();
                self.info(msg);
            }
            Ok(None) => {}
            Err(e) => self.error(e),
        }
    }
}

fn create(tree: &mut Tree, dir: &Path, text: &str) -> Result<Option<String>, String> {
    let target = dir.join(text.trim_end_matches('/'));
    if target.exists() {
        return Err(format!("{} already exists", tree.relative(&target)));
    }
    let made = if text.ends_with('/') {
        fs::create_dir_all(&target)
    } else {
        target.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::File::create_new(&target).map(|_| ()))
    };
    made.map_err(|e| format!("Cannot create {}: {e}", tree.relative(&target)))?;
    tree.reveal(&target);
    Ok(Some(format!("Created {}", tree.relative(&target))))
}

fn rename(tree: &mut Tree, from: &Path, to: &Path) -> Result<Option<String>, String> {
    if to == from {
        return Ok(None);
    }
    if to.exists() {
        return Err(format!("{} already exists", tree.relative(to)));
    }
    to.parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|_| fs::rename(from, to))
        .map_err(|e| format!("Cannot rename: {e}"))?;
    if tree.expanded.remove(from) {
        tree.expanded.insert(to.to_path_buf());
    }
    tree.reveal(to);
    Ok(Some(format!("Renamed to {}", tree.relative(to))))
}

fn delete(tree: &mut Tree, path: &Path, answer: &str) -> Result<Option<String>, String> {
    let is_dir = path.is_dir() && !path.is_symlink();
    let full = is_dir && fs::read_dir(path).is_ok_and(|mut d| d.next().is_some());
    let confirmed = if full { answer == "yes" } else { matches!(answer, "y" | "yes") };
    if !confirmed {
        return Ok(Some("Nothing deleted".into()));
    }
    let removed = if full {
        fs::remove_dir_all(path)
    } else if is_dir {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|e| format!("Cannot delete {}: {e}", tree.relative(path)))?;
    let shown = tree.relative(path);
    tree.expanded.remove(path);
    tree.rebuild();
    Ok(Some(format!("Deleted {shown}")))
}
