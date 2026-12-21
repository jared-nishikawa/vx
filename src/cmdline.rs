//! The `:` command line, the `/` and `?` search prompts, and ex commands.

use crate::buffer::Pos;
use crate::editor::{CmdLine, Editor, Mode};
use crate::key::Key;
use crate::layout::Dir;
use crate::search;
use std::path::Path;

/// A `:s///c` in progress: each match is offered in turn.
pub struct Confirm {
    re: regex::Regex,
    rep: String,
    global: bool,
    /// Where the search for the next match starts (byte offset in line).
    line: usize,
    off: usize,
    /// Last line of the range; grows when a replacement adds lines.
    last: usize,
    /// The match being offered, as byte offsets in `line`.
    hit: (usize, usize),
    asked: bool,
    subs: usize,
}

impl Editor {
    pub fn open_cmdline(&mut self, kind: char, text: &str) {
        self.cmd = Some(CmdLine {
            kind,
            text: text.to_string(),
            hist: None,
            stem: String::new(),
            origin: (self.win().cur, self.win().top),
        });
        self.mode = Mode::Command;
        self.shell_pane = false;
    }

    fn close_cmdline(&mut self) -> Option<CmdLine> {
        self.mode = Mode::Normal;
        self.wild = None;
        self.search.preview = None;
        self.cmd.take()
    }

    pub fn cmdline_key(&mut self, key: Key) {
        let Some(kind) = self.cmd.as_ref().map(|c| c.kind) else {
            self.mode = Mode::Normal;
            return;
        };
        self.wild = None;
        // The shell pane stays until Esc: its prompt survives an empty
        // Backspace, and Ctrl-c stops a running command first.
        let pane = kind == '!' && self.shell_pane;
        let running = self.job.as_ref().is_some_and(|j| j.running());
        let empty = self.cmd.as_ref().is_some_and(|c| c.text.is_empty());
        match key {
            Key::Ctrl('c') if pane && running => {
                if let Some(j) = &self.job {
                    j.kill();
                }
            }
            Key::Backspace if pane && empty => {}
            Key::Esc | Key::Ctrl('c') if pane => {
                self.close_cmdline();
                self.overlay = false;
                self.shell_pane = false;
            }
            Key::Esc | Key::Ctrl('c') => self.cancel_cmdline(),
            Key::Enter => {
                let Some(c) = self.close_cmdline() else { return };
                // `:!cmd` and the `!` prompt are the same thing, so each
                // one's history shows up in the other. A bare `!` or `!!`
                // (show or rerun the last one) is not worth keeping.
                let shell = match kind {
                    '!' => Some(c.text.as_str()),
                    ':' => c.text.strip_prefix('!'),
                    _ => None,
                };
                match shell.map(str::trim) {
                    Some("" | "!") => {}
                    Some(shell) => {
                        self.remember('!', shell);
                        self.remember(':', &format!("!{shell}"));
                    }
                    None => self.remember(kind, &c.text),
                }
                if kind == ':' {
                    self.exec_ex(&c.text);
                } else if kind == '!' {
                    // Enter on an empty prompt just puts it away.
                    if !c.text.trim().is_empty() {
                        self.run_shell(&c.text);
                    }
                    // In the shell pane the prompt is ready again at once.
                    if pane {
                        self.open_cmdline('!', "");
                        self.shell_pane = true;
                    }
                } else {
                    self.win_mut().cur = c.origin.0;
                    self.win_mut().top = c.origin.1;
                    self.run_search(&c.text, kind == '/');
                }
            }
            Key::Backspace => {
                let empty = self.cmd.as_ref().is_some_and(|c| c.text.is_empty());
                if empty {
                    self.cancel_cmdline();
                } else if let Some(c) = &mut self.cmd {
                    c.text.pop();
                    c.hist = None;
                    self.cmdline_changed();
                }
            }
            Key::Ctrl('u') => {
                if let Some(c) = &mut self.cmd {
                    c.text.clear();
                    c.hist = None;
                }
                self.cmdline_changed();
            }
            Key::Ctrl('w') => {
                if let Some(c) = &mut self.cmd {
                    let trimmed = c.text.trim_end();
                    let cut = trimmed.rfind(|ch: char| ch.is_whitespace() || ch == '/').map_or(0, |i| i + 1);
                    c.text.truncate(cut);
                    c.hist = None;
                }
                self.cmdline_changed();
            }
            Key::Up => self.history_step(true, true),
            Key::Down => self.history_step(false, true),
            Key::Ctrl('p') => self.history_step(true, false),
            Key::Ctrl('n') => self.history_step(false, false),
            Key::Tab if kind == ':' || kind == '!' => self.complete_path(),
            Key::Char(ch) => {
                if let Some(c) = &mut self.cmd {
                    c.text.push(ch);
                    c.hist = None;
                }
                self.cmdline_changed();
            }
            _ => {}
        }
    }

    fn cancel_cmdline(&mut self) {
        if let Some(c) = self.close_cmdline()
            && (c.kind == '/' || c.kind == '?') {
                self.win_mut().cur = c.origin.0;
                self.win_mut().top = c.origin.1;
            }
    }

    fn remember(&mut self, kind: char, text: &str) {
        if text.is_empty() {
            return;
        }
        let hist = self.history.entry(kind).or_default();
        hist.retain(|h| h != text);
        hist.push(text.to_string());
    }

    /// Walk the history. With `filter` (the arrow keys) only entries that
    /// start with what was typed are offered, as in vim; `Ctrl-p` and
    /// `Ctrl-n` walk all of it.
    fn history_step(&mut self, older: bool, filter: bool) {
        let Some(c) = &mut self.cmd else { return };
        let hist = self.history.entry(c.kind).or_default();
        if c.hist.is_none() {
            c.stem = c.text.clone();
        }
        let fits = |i: &usize| !filter || hist[*i].starts_with(c.stem.as_str());
        let found = match (c.hist, older) {
            (None, true) => (0..hist.len()).rev().find(fits),
            (None, false) => return,
            (Some(i), true) => (0..i.min(hist.len())).rev().find(fits).or(Some(i)),
            (Some(i), false) => (i + 1..hist.len()).find(fits),
        };
        match found {
            Some(i) if i < hist.len() => {
                c.hist = Some(i);
                c.text = hist[i].clone();
            }
            // Past the newest entry: back to what was typed.
            _ if c.hist.is_some() => {
                c.hist = None;
                c.text = c.stem.clone();
            }
            _ => return,
        }
        self.cmdline_changed();
    }

    /// Incremental search: show where the pattern typed so far would land.
    pub fn cmdline_changed(&mut self) {
        let Some(c) = &self.cmd else { return };
        if c.kind != '/' && c.kind != '?' {
            return;
        }
        let (origin, fwd) = (c.origin, c.kind == '/');
        let re = search::compile(&c.text);
        self.win_mut().cur = origin.0;
        self.win_mut().top = origin.1;
        if let Some(re) = &re
            && let Some(pos) = self.buf().find(re, origin.0.pos, fwd) {
                self.set_cur(pos);
            }
        self.search.preview = re;
    }

    /// Commit a search typed at the prompt. An empty pattern reuses the
    /// last one.
    fn run_search(&mut self, pattern: &str, fwd: bool) {
        let re = if pattern.is_empty() {
            self.search.fwd = fwd;
            self.search.hl = true;
            self.search.regex.clone()
        } else {
            let re = search::compile(pattern);
            if let Some(re) = &re {
                self.search.set(pattern.to_string(), re.clone(), fwd);
            }
            re
        };
        let Some(re) = re else {
            self.error("No previous search pattern");
            return;
        };
        match self.buf().find(&re, self.cur(), fwd) {
            Some(pos) => self.set_cur(pos),
            None => self.error(format!("Pattern not found: {}", self.search.pattern)),
        }
    }

    /// Tab on the command line completes a file name.
    fn complete_path(&mut self) {
        let Some(c) = &self.cmd else { return };
        // The word being completed starts after the last space, or at the
        // start of a shell command.
        let start = match c.text.rfind(' ') {
            Some(i) => i + 1,
            None if c.kind == '!' => 0,
            None => return,
        };
        let partial = &c.text[start..];
        let (dir, prefix) = match partial.rfind('/') {
            Some(i) => (&partial[..=i], &partial[i + 1..]),
            None => ("", partial),
        };
        let Ok(entries) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else { return };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let mut name = e.file_name().to_str()?.to_string();
                if !name.starts_with(prefix) || (prefix.is_empty() && name.starts_with('.')) {
                    return None;
                }
                if e.path().is_dir() {
                    name.push('/');
                }
                Some(name)
            })
            .collect();
        names.sort();
        let Some(first) = names.first() else { return };
        let mut common = first.clone();
        for n in &names {
            let shared = common.chars().zip(n.chars()).take_while(|(a, b)| a == b).count();
            common = common.chars().take(shared).collect();
        }
        let text = format!("{}{dir}{common}", &c.text[..start]);
        if names.len() > 1 {
            self.wild = Some(names.join("  "));
        }
        if let Some(c) = &mut self.cmd {
            c.text = text;
        }
    }

    // ----- ex commands ---------------------------------------------------

    pub fn exec_ex(&mut self, line: &str) {
        let line = line.trim_start_matches(':').trim();
        if line.is_empty() {
            return;
        }
        let (range, rest) = match self.parse_range(line) {
            Ok(r) => r,
            Err(e) => return self.error(e),
        };
        let rest = rest.trim_start();
        if rest.is_empty() {
            if let Some((_, l2)) = range {
                let col = self.buf().first_nonblank(l2);
                self.set_cur(Pos::new(l2, col));
            }
            return;
        }
        if let Some(cmd) = rest.strip_prefix('!') {
            return self.run_shell(cmd);
        }
        let name_len = rest.chars().take_while(|c| c.is_ascii_alphabetic()).count();
        let (mut name, mut args) = rest.split_at(name_len);
        if name == "substitute" {
            name = "s";
        }
        let bang = args.starts_with('!');
        if bang {
            args = &args[1..];
        }
        let args = args.trim();
        let cur_line = self.cur().line;
        let (l1, l2) = range.unwrap_or((cur_line, cur_line));

        match name {
            "w" | "write" => {
                self.write(args);
            }
            "wa" | "wall" => {
                self.write_all();
            }
            "q" | "quit" => self.quit_window(bang),
            "qa" | "qall" => self.try_quit(bang),
            "sp" | "split" | "vs" | "vsp" | "vsplit" => {
                self.split(if name.starts_with('v') { Dir::Row } else { Dir::Column });
                if !args.is_empty() {
                    self.open(Path::new(args));
                }
            }
            "clo" | "close" => {
                if !self.close_window() {
                    self.error("Cannot close the last window");
                }
            }
            "on" | "only" => self.only(),
            "wq" | "x" | "xit" => {
                let needs_write = name == "wq" || self.buf().modified() || !args.is_empty();
                if !needs_write || self.write(args) {
                    self.quit_window(bang);
                }
            }
            "wqa" | "wqall" | "xa" | "xall" => {
                if self.write_all() {
                    self.try_quit(bang);
                }
            }
            "e" | "edit" => {
                if args.is_empty() {
                    if !bang {
                        return self.error("No file name (use :e! to reload)");
                    }
                    self.reload();
                } else {
                    self.open(Path::new(args));
                }
            }
            "b" | "buffer" => self.pick_buffer(args),
            "bn" | "bnext" => self.cycle_buffer(true),
            "bp" | "bprev" | "bprevious" | "bN" | "bNext" => self.cycle_buffer(false),
            "bd" | "bdelete" => {
                let b = self.win().buf;
                if self.bufs[b].modified() && !bang {
                    return self.error("No write since last change (add ! to override)");
                }
                self.close_buffer(b);
            }
            "ls" | "buffers" => {
                let cur = self.win().buf;
                let list: Vec<String> = self
                    .bufs
                    .iter()
                    .enumerate()
                    .map(|(i, b)| format!("{}{} {}{}", i + 1, if i == cur { "%" } else { "" }, b.name(), if b.modified() { "+" } else { "" }))
                    .collect();
                self.info(list.join("   "));
            }
            "noh" | "nohl" | "nohlsearch" => self.search.hl = false,
            "gr" | "grep" => self.open_grep(args),
            "rename" => self.lsp_rename(args.trim()),
            "d" | "delete" => {
                let region = self.line_region(l1, l2);
                self.apply_op(crate::parse::Op::Delete, region, None, 1);
            }
            "s" => self.substitute(l1, l2, args),
            _ => self.error(format!("Not an editor command: {rest}")),
        }
    }

    /// Parse a leading line range such as `%`, `3,7` or `'<,'>`.
    fn parse_range<'a>(&self, s: &'a str) -> Result<(Option<(usize, usize)>, &'a str), String> {
        if let Some(rest) = s.strip_prefix('%') {
            return Ok((Some((0, self.buf().last_line())), rest));
        }
        let (first, rest) = self.parse_address(s)?;
        let Some(first) = first else { return Ok((None, s)) };
        if let Some(after) = rest.strip_prefix(',') {
            let (second, rest) = self.parse_address(after)?;
            let second = second.unwrap_or(first);
            return Ok((Some((first.min(second), first.max(second))), rest));
        }
        Ok((Some((first, first)), rest))
    }

    fn parse_address<'a>(&self, s: &'a str) -> Result<(Option<usize>, &'a str), String> {
        let last = self.buf().last_line();
        let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
        let (mut line, mut rest) = if digits > 0 {
            let n: usize = s[..digits].parse().map_err(|_| "Invalid range".to_string())?;
            (Some(n.saturating_sub(1)), &s[digits..])
        } else if let Some(r) = s.strip_prefix('.') {
            (Some(self.cur().line), r)
        } else if let Some(r) = s.strip_prefix('$') {
            (Some(last), r)
        } else if s.starts_with("'<") || s.starts_with("'>") {
            let (l1, l2) = self.last_visual_lines().ok_or("No visual selection yet")?;
            (Some(if s.starts_with("'<") { l1 } else { l2 }), &s[2..])
        } else {
            (None, s)
        };
        // Offsets: `.+3`, `$-1`, `+2`.
        while rest.starts_with('+') || rest.starts_with('-') {
            let sign = rest.starts_with('+');
            let digits = rest[1..].chars().take_while(|c| c.is_ascii_digit()).count();
            let n: usize = if digits == 0 { 1 } else { rest[1..1 + digits].parse().unwrap_or(1) };
            let base = line.unwrap_or(self.cur().line);
            line = Some(if sign { base + n } else { base.saturating_sub(n) });
            rest = &rest[1 + digits..];
        }
        Ok((line.map(|l| l.min(last)), rest))
    }

    /// Write the current buffer; returns whether it worked.
    fn write(&mut self, path: &str) -> bool {
        let path = (!path.is_empty()).then(|| Path::new(path));
        match self.buf_mut().save(path) {
            Ok((written, lines)) => {
                let name = self.buf().name();
                let shown = if self.buf().path.as_deref() == Some(written.as_path()) { name } else { written.display().to_string() };
                self.info(format!("\"{shown}\" {lines}L written"));
                self.refresh_tree();
                self.buf_mut().refresh_base();
                true
            }
            Err(e) => {
                self.error(format!("Cannot write: {e}"));
                false
            }
        }
    }

    fn write_all(&mut self) -> bool {
        for i in 0..self.bufs.len() {
            if self.bufs[i].modified()
                && let Err(e) = self.bufs[i].save(None) {
                    let name = self.bufs[i].name();
                    self.error(format!("Cannot write {name}: {e}"));
                    return false;
                }
        }
        true
    }

    /// `:q`: close the file tree if it has focus, else the window, and
    /// quit when that was the last window.
    fn quit_window(&mut self, force: bool) {
        if self.tree_focus && self.tree.is_some() {
            self.toggle_tree();
        } else if !self.close_window() {
            self.try_quit(force);
        }
    }

    fn try_quit(&mut self, force: bool) {
        if !force
            && let Some(b) = self.bufs.iter().find(|b| b.modified()) {
                let name = b.name();
                return self.error(format!("No write since last change: {name} (add ! to override)"));
            }
        if let Some(job) = &self.job {
            job.kill();
        }
        self.save_state();
        self.quit = true;
    }

    fn reload(&mut self) {
        let Some(path) = self.buf().path.clone() else { return self.error("No file name") };
        match crate::buffer::Buffer::open(&path) {
            Ok((buf, _)) => {
                let cur = self.cur();
                *self.buf_mut() = buf;
                self.set_cur(cur);
            }
            Err(e) => self.error(format!("{}: {e}", path.display())),
        }
    }

    /// `:b N` or `:b name`.
    fn pick_buffer(&mut self, arg: &str) {
        if arg.is_empty() {
            return;
        }
        let found = match arg.parse::<usize>() {
            Ok(n) => (n >= 1 && n <= self.bufs.len()).then(|| n - 1),
            Err(_) => self.bufs.iter().position(|b| b.name().contains(arg)),
        };
        match found {
            Some(i) => self.switch_to(i),
            None => self.error(format!("No matching buffer for {arg}")),
        }
    }

    /// `:s/pattern/replacement/flags` over lines `l1..=l2`.
    fn substitute(&mut self, l1: usize, l2: usize, args: &str) {
        let mut chars = args.chars();
        let Some(delim) = chars.next() else { return self.error("Usage: :s/pattern/replacement/[g]") };
        if delim.is_alphanumeric() || delim.is_whitespace() {
            return self.error("Usage: :s/pattern/replacement/[g]");
        }
        // Split on unescaped delimiters.
        let mut parts = vec![String::new()];
        let mut escaped = false;
        for c in chars {
            if parts.len() < 3 && c == delim && !escaped {
                parts.push(String::new());
                continue;
            }
            let part = parts.last_mut().unwrap();
            if escaped && c != delim {
                part.push('\\');
            }
            escaped = c == '\\' && !escaped;
            if !escaped {
                part.push(c);
            }
        }
        if escaped {
            parts.last_mut().unwrap().push('\\');
        }
        let pattern = parts[0].clone();
        let replacement = search::translate_replacement(parts.get(1).map_or("", |s| s.as_str()));
        let flags = parts.get(2).map_or("", |s| s.as_str());
        let global = flags.contains('g');

        let re = if pattern.is_empty() { self.search.regex.clone() } else { search::compile(&pattern) };
        let Some(re) = re else { return self.error("No previous search pattern") };
        if !pattern.is_empty() {
            let fwd = self.search.fwd;
            self.search.set(pattern.clone(), re.clone(), fwd);
        }

        if flags.contains('c') {
            self.confirm = Some(Confirm {
                re,
                rep: replacement,
                global,
                line: l1,
                off: 0,
                last: l2,
                hit: (0, 0),
                asked: false,
                subs: 0,
            });
            return self.confirm_seek();
        }

        let (mut subs, mut lines, mut last_line) = (0, 0, None);
        // Bottom up, so a replacement that adds lines does not shift the
        // lines still to be processed.
        for line in (l1..=l2).rev() {
            let text = self.buf().line_string(line);
            let hits = re.find_iter(&text).count();
            if hits == 0 {
                continue;
            }
            let new = if global { re.replace_all(&text, replacement.as_str()) } else { re.replace(&text, replacement.as_str()) };
            if new == text {
                continue;
            }
            let start = self.buf().line_start(line);
            self.buf_mut().remove(start, start + text.chars().count());
            self.buf_mut().insert(start, &new);
            subs += if global { hits } else { 1 };
            lines += 1;
            last_line.get_or_insert(line + new.matches('\n').count());
        }
        match last_line {
            None => self.error(format!("Pattern not found: {}", self.search.pattern)),
            Some(line) => {
                let line = line.min(self.buf().last_line());
                let col = self.buf().first_nonblank(line);
                self.set_cur(Pos::new(line, col));
                if lines > 1 {
                    self.info(format!("{subs} substitutions on {lines} lines"));
                }
            }
        }
    }

    /// Move to the next match of a confirmed substitute and ask about
    /// it, or finish when there are none left.
    fn confirm_seek(&mut self) {
        let Some(mut c) = self.confirm.take() else { return };
        while c.line <= c.last.min(self.buf().last_line()) {
            let text = self.buf().line_string(c.line);
            if c.off <= text.len()
                && let Some(m) = c.re.find_at(&text, c.off) {
                    c.hit = (m.start(), m.end());
                    c.asked = true;
                    let col = text[..m.start()].chars().count();
                    self.set_cur(Pos::new(c.line, col));
                    self.info(format!("replace with {} (y/n/a/q/l)?", c.rep));
                    self.confirm = Some(c);
                    return;
                }
            c.line += 1;
            c.off = 0;
        }
        if !c.asked {
            self.error(format!("Pattern not found: {}", self.search.pattern));
        } else {
            self.info(format!("{} substitution{}", c.subs, if c.subs == 1 { "" } else { "s" }));
        }
    }

    /// Carry out (or skip) the offered match and step past it.
    fn confirm_step(&mut self, replace: bool) {
        let Some(c) = &mut self.confirm else { return };
        let (line, (s, e)) = (c.line, c.hit);
        let text = self.bufs[self.wins[self.focus].buf].line_string(line);
        let mut end = e;
        let mut added = 0;
        if replace && let Some(caps) = c.re.captures_at(&text, s) {
            let mut out = String::new();
            caps.expand(&c.rep, &mut out);
            added = out.matches('\n').count();
            end = if added > 0 { out.len() - out.rfind('\n').unwrap() - 1 } else { s + out.len() };
            c.subs += 1;
            c.last += added;
            let (from, to) = (text[..s].chars().count(), text[..e].chars().count());
            let start = self.buf().line_start(line);
            self.buf_mut().remove(start + from, start + to);
            self.buf_mut().insert(start + from, &out);
        }
        let last_line = self.buf().last_line();
        let Some(c) = &mut self.confirm else { return };
        c.line += added;
        c.off = end;
        let now = if c.line <= last_line { self.bufs[self.wins[self.focus].buf].line_string(c.line) } else { String::new() };
        if !c.global {
            c.line += 1;
            c.off = 0;
        } else if s == e {
            // An empty match must not be found again.
            match now[c.off.min(now.len())..].chars().next() {
                Some(ch) => c.off += ch.len_utf8(),
                None => {
                    c.line += 1;
                    c.off = 0;
                }
            }
        }
    }

    /// A key while a confirmed substitute is asking.
    pub fn confirm_key(&mut self, key: Key) {
        match key {
            Key::Char('y') => self.confirm_step(true),
            Key::Char('n') => self.confirm_step(false),
            Key::Char('l') => {
                self.confirm_step(true);
                if let Some(c) = &mut self.confirm {
                    c.line = usize::MAX - 1;
                }
            }
            Key::Char('a') => {
                // Everything left, without asking.
                while self.confirm.is_some() {
                    self.confirm_step(true);
                    self.confirm_seek();
                }
                return;
            }
            Key::Char('q') | Key::Esc | Key::Ctrl('c') => {
                if let Some(c) = &mut self.confirm {
                    c.line = usize::MAX - 1;
                }
            }
            _ => {}
        }
        self.confirm_seek();
    }

    /// The match a confirmed substitute is asking about: line and char
    /// columns.
    pub fn confirm_span(&self) -> Option<(usize, usize, usize)> {
        let c = self.confirm.as_ref()?;
        let text = self.buf().line_string(c.line);
        let (s, e) = (c.hit.0.min(text.len()), c.hit.1.min(text.len()));
        Some((c.line, text[..s].chars().count(), text[..e].chars().count()))
    }
}
