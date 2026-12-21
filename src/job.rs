//! Shell commands. A command runs in the background and streams its
//! output back as events; the output shows in an overlay, and any
//! `file:line:col` in it feeds the jump list.

use crate::buffer::Pos;
use crate::editor::{Editor, Event};
use crate::key::Key;
use regex::Regex;
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// Output beyond this many bytes is dropped.
const MAX_OUTPUT: usize = 20 * 1024 * 1024;
const MAX_PLACES: usize = 2000;

#[derive(Clone, Debug)]
pub enum JobMsg {
    Output(u64, Vec<u8>),
    /// The exit code, or `None` if a signal ended it.
    Exit(u64, Option<i32>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done(Option<i32>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Esc {
    None,
    /// Just saw ESC.
    Start,
    /// Inside `ESC [ ... final`.
    Csi,
    /// Inside `ESC ] ... BEL` or `ESC \`.
    Osc,
}

pub struct Job {
    pub id: u64,
    pub cmd: String,
    /// Finished output lines.
    pub lines: Vec<String>,
    /// The line still being written.
    pub partial: String,
    pub state: JobState,
    pub pid: u32,
    pub started: Instant,
    pub took: Option<Duration>,
    /// Lines scrolled up from the end; zero follows new output.
    pub scroll: usize,
    pub truncated: bool,
    size: usize,
    carry: Vec<u8>,
    cr: bool,
    esc: Esc,
}

/// A block of text shown in the same place as command output, such as a
/// diff preview.
pub struct Panel {
    pub title: String,
    pub lines: Vec<String>,
    /// Lines scrolled up from the end.
    pub scroll: usize,
    /// Colour the lines as a diff.
    pub diff: bool,
}

impl Job {
    fn new(id: u64, cmd: String, pid: u32) -> Job {
        Job {
            id,
            cmd,
            lines: Vec::new(),
            partial: String::new(),
            state: JobState::Running,
            pid,
            started: Instant::now(),
            took: None,
            scroll: 0,
            truncated: false,
            size: 0,
            carry: Vec::new(),
            cr: false,
            esc: Esc::None,
        }
    }

    pub fn running(&self) -> bool {
        self.state == JobState::Running
    }

    /// Lines to show, including the one in progress.
    pub fn line_count(&self) -> usize {
        self.lines.len() + usize::from(!self.partial.is_empty())
    }

    pub fn line(&self, i: usize) -> &str {
        self.lines.get(i).map_or(self.partial.as_str(), |s| s.as_str())
    }

    /// Add raw output: decode it, drop terminal escape sequences, and
    /// treat a bare carriage return as "start this line again".
    fn push(&mut self, bytes: &[u8]) {
        if self.size >= MAX_OUTPUT {
            self.truncated = true;
            return;
        }
        self.size += bytes.len();
        self.carry.extend_from_slice(bytes);
        let carry = std::mem::take(&mut self.carry);
        // Hold back an incomplete UTF-8 sequence for the next chunk.
        let (text, rest) = match std::str::from_utf8(&carry) {
            Ok(s) => (s.to_string(), &[][..]),
            Err(e) if e.error_len().is_none() => {
                let (good, rest) = carry.split_at(e.valid_up_to());
                (String::from_utf8_lossy(good).into_owned(), rest)
            }
            Err(_) => (String::from_utf8_lossy(&carry).into_owned(), &[][..]),
        };
        self.carry = rest.to_vec();
        for c in text.chars() {
            match self.esc {
                Esc::Start => {
                    self.esc = match c {
                        '[' => Esc::Csi,
                        ']' => Esc::Osc,
                        _ => Esc::None,
                    };
                    continue;
                }
                Esc::Csi => {
                    if ('@'..='~').contains(&c) {
                        self.esc = Esc::None;
                    }
                    continue;
                }
                Esc::Osc => {
                    if c == '\x07' || c == '\\' {
                        self.esc = Esc::None;
                    }
                    continue;
                }
                Esc::None => {}
            }
            match c {
                '\x1b' => self.esc = Esc::Start,
                '\n' => {
                    self.cr = false;
                    self.lines.push(std::mem::take(&mut self.partial));
                }
                '\r' => self.cr = true,
                '\x08' => {
                    self.partial.pop();
                }
                '\t' => self.put(c),
                c if c.is_control() => {}
                c => self.put(c),
            }
        }
    }

    fn put(&mut self, c: char) {
        if self.cr {
            self.partial.clear();
            self.cr = false;
        }
        self.partial.push(c);
    }

    fn finish(&mut self, code: Option<i32>) {
        if !self.partial.is_empty() {
            self.lines.push(std::mem::take(&mut self.partial));
        }
        self.state = JobState::Done(code);
        self.took = Some(self.started.elapsed());
    }

    /// Ask the command, and anything it started, to stop.
    pub fn kill(&self) {
        if self.running() {
            // SAFETY: killpg only sends a signal; the pid is the process
            // group this job was started in.
            unsafe { libc::killpg(self.pid as i32, libc::SIGTERM) };
        }
    }

    /// Short description for the status line, with the command cut to
    /// `max` chars.
    pub fn summary(&self, max: usize) -> String {
        let cmd: String = if self.cmd.chars().count() > max {
            self.cmd.chars().take(max.saturating_sub(1)).chain(['…']).collect()
        } else {
            self.cmd.clone()
        };
        let secs = |d: Duration| {
            if d.as_secs() >= 10 { format!("{}s", d.as_secs()) } else { format!("{:.1}s", d.as_secs_f32()) }
        };
        match self.state {
            JobState::Running => format!("⟳ {cmd} {}s", self.started.elapsed().as_secs()),
            JobState::Done(Some(0)) => format!("✓ {cmd} {}", secs(self.took.unwrap_or_default())),
            JobState::Done(Some(code)) => format!("✗ {cmd} exit {code}"),
            JobState::Done(None) => format!("✗ {cmd} stopped"),
        }
    }
}

/// Start `cmd` with the user's shell. Output and the exit status arrive
/// on `tx`.
fn spawn(id: u64, cmd: &str, dir: &Path, tx: Sender<Event>) -> std::io::Result<Job> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "sh".into());
    let (mut reader, writer) = std::io::pipe()?;
    let mut child = {
        // stdout and stderr share one pipe, so their order is kept. The
        // command gets its own process group so all of it can be stopped.
        let mut c = Command::new(shell);
        c.arg("-c").arg(cmd).current_dir(dir).stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer).process_group(0);
        c.spawn()?
    };
    let pid = child.id();
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(Event::Job(JobMsg::Output(id, buf[..n].to_vec()))).is_err() {
                        break;
                    }
                }
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        let _ = tx.send(Event::Job(JobMsg::Exit(id, code)));
    });
    Ok(Job::new(id, cmd.to_string(), pid))
}

// ----- places in output --------------------------------------------------

/// A location named in command output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    /// Zero-based.
    pub line: usize,
    pub col: usize,
    /// What the output said about it.
    pub text: String,
}

/// `path:line` or `path:line:col`, as compilers, grep and most tools
/// print.
static COLON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:^|[\s("'\[=])([^\s:("'\[\]=]+):(\d+)(?::(\d+))?"#).unwrap());
/// Python tracebacks.
static PYTHON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"File "([^"]+)", line (\d+)"#).unwrap());
/// `path(line,col)`, as tsc and MSVC print.
static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([^\s(:"']+)\((\d+),(\d+)\)"#).unwrap());

/// Find the places output lines point at. Only paths that exist as files
/// (relative to `dir`) count, which keeps times and URLs out.
pub fn find_places(lines: &[String], dir: &Path) -> Vec<Place> {
    let mut known: HashMap<String, Option<PathBuf>> = HashMap::new();
    let mut resolve = |name: &str| -> Option<PathBuf> {
        known
            .entry(name.to_string())
            .or_insert_with(|| {
                let path = dir.join(name.strip_prefix("./").unwrap_or(name));
                path.is_file().then(|| std::path::absolute(&path).unwrap_or(path))
            })
            .clone()
    };
    let mut places = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if places.len() >= MAX_PLACES {
            break;
        }
        let found = [&*PYTHON, &*COLON, &*PAREN].iter().find_map(|re| {
            re.captures_iter(line).find_map(|c| {
                let path = resolve(&c[1])?;
                let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<usize>().ok());
                Some((path, num(2)?, num(3).unwrap_or(1)))
            })
        });
        let Some((path, line_nr, col)) = found else { continue };
        // rustc puts the message on the line above the `-->` pointer.
        let trimmed = line.trim();
        let text = if trimmed.starts_with("-->") && i > 0 { lines[i - 1].trim() } else { trimmed };
        places.push(Place { path, line: line_nr.saturating_sub(1), col: col.saturating_sub(1), text: text.to_string() });
    }
    places
}

// ----- editor side -------------------------------------------------------

impl Editor {
    /// Replace an unescaped `%` with the current file's name, as `:!`
    /// does in vim.
    fn expand_percent(&self, cmd: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut chars = cmd.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&'%') => {
                    chars.next();
                    out.push('%');
                }
                '%' => {
                    if self.buf().path.is_none() {
                        return Err("No file name to put in place of %".into());
                    }
                    out.push_str(&self.buf().name());
                }
                c => out.push(c),
            }
        }
        Ok(out)
    }

    /// Run a shell command in the background and show its output. An
    /// empty command runs the last one again.
    pub fn run_shell(&mut self, cmd: &str) {
        let cmd = cmd.trim();
        // A bare `:!` is how the last output gets looked at again in vim.
        if cmd.is_empty() {
            return self.show_output();
        }
        let cmd = if cmd == "!" {
            match &self.last_shell {
                Some(last) => last.clone(),
                None => return self.error("No previous command"),
            }
        } else {
            match self.expand_percent(cmd) {
                Ok(c) => c,
                Err(e) => return self.error(e),
            }
        };
        if self.job.as_ref().is_some_and(|j| j.running()) {
            return self.error("A command is still running (<leader>o shows it, Ctrl-c there stops it)");
        }
        let Some(tx) = self.events.clone() else { return self.error("Commands cannot run here") };
        let dir = std::env::current_dir().unwrap_or_default();
        self.job_seq += 1;
        match spawn(self.job_seq, &cmd, &dir, tx) {
            Ok(job) => {
                self.last_shell = Some(cmd);
                self.job = Some(job);
                self.job_dir = dir;
                self.overlay = true;
            }
            Err(e) => self.error(format!("Cannot run the command: {e}")),
        }
    }

    /// `<leader>r`: write every changed file, then run the last command
    /// again (the `:w` then `:!<Up>` round trip in one key).
    pub fn save_and_rerun(&mut self) {
        for i in 0..self.bufs.len() {
            if self.bufs[i].path.is_none() || !self.bufs[i].modified() {
                continue;
            }
            if let Err(e) = self.bufs[i].save(None) {
                let name = self.bufs[i].name();
                return self.error(format!("Cannot write {name}: {e}"));
            }
            self.bufs[i].refresh_base();
        }
        self.refresh_tree();
        self.run_shell("!");
    }

    pub fn job_event(&mut self, msg: JobMsg) {
        let Some(job) = &mut self.job else { return };
        match msg {
            JobMsg::Output(id, bytes) if id == job.id => job.push(&bytes),
            JobMsg::Exit(id, code) if id == job.id => {
                job.finish(code);
                self.places = find_places(&job.lines, &self.job_dir);
                self.place_at = None;
                // The command may have changed files or git's index.
                self.refresh_tree();
                self.refresh_git();
            }
            _ => {}
        }
    }

    /// `<leader>o`: show the last command's output again, with a prompt
    /// under it ready for the next command.
    pub fn show_output(&mut self) {
        // With nothing run yet there is only the prompt.
        self.overlay = self.job.is_some();
        self.open_cmdline('!', "");
        self.shell_pane = true;
    }

    /// Rows the overlay's text area can use.
    pub fn overlay_rows(&self) -> usize {
        (self.size.1 as usize).saturating_sub(2) * 7 / 10
    }

    /// A key while the output overlay or a text panel is up. Returns
    /// false when the key should go on to the editor after closing it.
    pub fn overlay_key(&mut self, k: Key) -> bool {
        let page = self.overlay_rows().max(2);
        // A text panel sits on top of command output.
        let (scroll, max, running) = match (&mut self.panel, &mut self.job) {
            (Some(p), _) => (&mut p.scroll, p.lines.len().saturating_sub(1), false),
            (None, Some(j)) => {
                let (max, running) = (j.line_count().saturating_sub(1), j.running());
                (&mut j.scroll, max, running)
            }
            (None, None) => {
                self.overlay = false;
                return false;
            }
        };
        match k {
            Key::Char('k') | Key::Ctrl('y') | Key::Up => *scroll = (*scroll + 1).min(max),
            Key::Char('j') | Key::Ctrl('e') | Key::Down => *scroll = scroll.saturating_sub(1),
            Key::Ctrl('u') => *scroll = (*scroll + page / 2).min(max),
            Key::Ctrl('d') => *scroll = scroll.saturating_sub(page / 2),
            Key::Ctrl('b') | Key::PageUp => *scroll = (*scroll + page - 1).min(max),
            Key::Ctrl('f') | Key::PageDown => *scroll = scroll.saturating_sub(page - 1),
            Key::Char('g') => *scroll = max,
            Key::Char('G') => *scroll = 0,
            Key::Ctrl('c') if running => {
                if let Some(j) = &self.job {
                    j.kill();
                }
            }
            _ => {
                let pass = matches!(k, Key::Char(':') | Key::Char('!'));
                if self.panel.take().is_none() {
                    self.overlay = false;
                }
                return !pass;
            }
        }
        true
    }

    /// `<leader>j` and `<leader>k`: go to the next or previous place the
    /// last command's output pointed at.
    pub fn jump(&mut self, forward: bool) {
        let n = self.places.len();
        if n == 0 {
            return self.error("No places to jump to (the last command named no files)");
        }
        let i = match (self.place_at, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) if i + 1 < n => i + 1,
            (Some(i), false) if i > 0 => i - 1,
            _ => return self.error(if forward { "No more places after this one" } else { "No places before this one" }),
        };
        let place = self.places[i].clone();
        self.open(&place.path);
        if self.buf().path.as_deref() != Some(place.path.as_path()) {
            return;
        }
        self.place_at = Some(i);
        self.set_cur(Pos::new(place.line, place.col));
        self.info(format!("[{}/{n}] {}", i + 1, place.text));
    }
}
