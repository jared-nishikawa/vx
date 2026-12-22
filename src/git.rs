//! Git change marks: each buffer is compared with the version of its file
//! in git's index, giving the hunks shown in the gutter.

use crate::buffer::{Buffer, Pos};
use crate::editor::Editor;
use crate::panel::Panel;
use similar::{DiffTag, TextDiff};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// A run of lines that differs from the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// First buffer line of the hunk; for a pure deletion, the line the
    /// removed text used to sit above.
    pub start: usize,
    /// Buffer lines in the hunk.
    pub added: usize,
    /// First line and count in the index version.
    pub base_start: usize,
    pub removed: usize,
}

impl Hunk {
    /// The buffer line the hunk is shown and reached at.
    pub fn line(&self) -> usize {
        if self.added == 0 { self.start.saturating_sub(1) } else { self.start }
    }

    fn contains(&self, line: usize) -> bool {
        self.line() <= line && line < (self.start + self.added).max(self.line() + 1)
    }
}

/// The text git's index holds for a file, or `None` when the file is not
/// tracked or not in a repository.
pub fn index_text(path: &Path) -> Option<String> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_str()?;
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["show", &format!(":./{name}")])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

impl Buffer {
    /// Set the text to compare against. Buffers always end in a newline,
    /// so the base is made to as well.
    pub fn set_base(&mut self, base: Option<String>) {
        self.base = base.map(|mut b| {
            if !b.ends_with('\n') {
                b.push('\n');
            }
            b
        });
        self.hunks_for = None;
    }

    /// Re-read the comparison text from git.
    pub fn refresh_base(&mut self) {
        let base = self.path.as_deref().and_then(index_text);
        self.set_base(base);
    }

    /// Bring `hunks` up to date with the text; cheap when nothing changed.
    pub fn update_hunks(&mut self) {
        if self.hunks_for == Some(self.version) {
            return;
        }
        self.hunks_for = Some(self.version);
        self.hunks.clear();
        let Some(base) = &self.base else { return };
        let text = self.rope.to_string();
        let diff = TextDiff::configure().timeout(Duration::from_millis(40)).diff_lines(base.as_str(), text.as_str());
        for op in diff.ops() {
            let (tag, old, new) = op.as_tag_tuple();
            if tag == DiffTag::Equal {
                continue;
            }
            // Changes that touch are one hunk.
            match self.hunks.last_mut() {
                Some(h) if h.start + h.added == new.start && h.base_start + h.removed == old.start => {
                    h.added += new.len();
                    h.removed += old.len();
                }
                _ => self.hunks.push(Hunk { start: new.start, added: new.len(), base_start: old.start, removed: old.len() }),
            }
        }
    }

    /// The gutter mark for a line: added, changed, or lines removed just
    /// below (or above, at the top of the file).
    pub fn sign(&self, line: usize) -> Option<char> {
        let h = self.hunks.iter().find(|h| h.contains(line))?;
        Some(match (h.added, h.removed) {
            (0, _) if h.start == 0 => '‾',
            (0, _) => '_',
            (_, 0) => '+',
            _ => '~',
        })
    }
}

impl Editor {
    /// Re-read git's version of every open file, after something may have
    /// changed the index.
    pub fn refresh_git(&mut self) {
        for b in &mut self.bufs {
            b.refresh_base();
        }
    }

    /// `]c` and `[c`: move to the next or previous changed hunk.
    pub fn goto_hunk(&mut self, forward: bool, count: usize) {
        let mut line = self.cur().line;
        for _ in 0..count {
            let b = self.buf();
            let next = if forward {
                b.hunks.iter().map(|h| h.line()).find(|&l| l > line)
            } else {
                b.hunks.iter().map(|h| h.line()).rfind(|&l| l < line)
            };
            match next {
                Some(l) => line = l,
                None => {
                    if b.base.is_none() {
                        self.error("This file is not tracked by git");
                    } else if b.hunks.is_empty() {
                        self.info("No changes");
                    } else {
                        self.info(if forward { "No more changes below" } else { "No more changes above" });
                    }
                    break;
                }
            }
        }
        if line != self.cur().line {
            let col = self.buf().first_nonblank(line);
            self.set_cur(Pos::new(line, col));
        }
    }

    /// `<leader>h`: show the diff of the hunk under the cursor.
    pub fn preview_hunk(&mut self) {
        let b = self.buf();
        let line = self.cur().line;
        let Some((i, h)) = b.hunks.iter().enumerate().find(|(_, h)| h.contains(line)) else {
            return self.info(if b.base.is_none() { "This file is not tracked by git" } else { "No change on this line" });
        };
        let base: Vec<&str> = b.base.as_deref().unwrap_or("").lines().collect();
        let mut lines = vec![format!("@@ -{},{} +{},{} @@", h.base_start + 1, h.removed, h.start + 1, h.added)];
        lines.extend(base.iter().skip(h.base_start).take(h.removed).map(|l| format!("-{l}")));
        lines.extend((h.start..h.start + h.added).map(|l| format!("+{}", b.line_string(l))));
        let title = format!("change {}/{} in {}", i + 1, b.hunks.len(), b.name());
        let rows = lines.len();
        self.panel = Some(Panel { title, lines, scroll: rows.saturating_sub(self.overlay_rows().max(1)), diff: true });
    }
}
