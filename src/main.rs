mod buffer;
mod cmdline;
mod editor;
mod exec;
mod git;
mod insert;
mod job;
mod key;
mod layout;
mod lsp;
mod motion;
mod parse;
mod picker;
mod render;
mod search;
mod syntax;
#[cfg(test)]
mod tests;
mod text;
mod tree;
mod visual;
mod window;

use crossterm::cursor::{Hide, MoveTo, SetCursorStyle, Show};
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste};
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{self, BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use editor::{Editor, Effect, Event};
use render::{CursorShape, Frame, Style};
use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;

const USAGE: &str = "vx - a vim-like terminal editor

Usage: vx [FILE]...

Options:
  -h, --help       Show this help
  -V, --version    Show the version";

fn main() -> ExitCode {
    let mut files = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("vx {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => files.push(arg),
        }
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("vx: input and output must be a terminal");
        return ExitCode::FAILURE;
    }

    let mut ed = Editor::new();
    ed.load_state(state_file());
    if let Ok((w, h)) = terminal::size() {
        ed.handle(Event::Resize(w, h));
    }
    for f in &files {
        ed.open(Path::new(f));
    }
    // A bare `vx` picks up where the last one in this directory left off.
    if files.is_empty()
        && let Some(file) = session_file() {
            ed.load_session(file);
        }
    if files.len() > 1 {
        ed.switch_to(0);
        ed.msg = None;
    }
    // Run the editor's housekeeping once so the first frame already has
    // highlighting and git marks.
    let (w, h) = ed.size;
    ed.handle(Event::Resize(w, h));

    match run(&mut ed) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vx: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Where cursor positions are remembered between sessions.
fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("vx/positions"))
}

/// Where the files open in this working directory are remembered.
fn session_file() -> Option<PathBuf> {
    let dir = std::env::current_dir().ok()?;
    // One file per directory, named after it: `%` stands for `/`.
    let name = dir.to_str()?.replace('%', "%%").replace('/', "%");
    Some(state_file()?.with_file_name("sessions").join(name))
}

fn enter_terminal() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)
}

fn leave_terminal() {
    let _ = execute!(io::stdout(), DisableBracketedPaste, SetCursorStyle::DefaultUserShape, Show, LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

fn run(ed: &mut Editor) -> io::Result<()> {
    enter_terminal()?;
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        leave_terminal();
        hook(info);
    }));

    // One channel carries everything the editor reacts to. Terminal input
    // is the only producer for now; jobs and LSP will add their own.
    let (tx, rx) = mpsc::channel::<Event>();
    ed.events = Some(tx.clone());
    ed.lsp_auto = true;
    // Now that servers can report back, start them for the open files.
    let (w, h) = ed.size;
    ed.handle(Event::Resize(w, h));
    std::thread::spawn(move || {
        while let Ok(ev) = event::read() {
            let events = match ev {
                event::Event::Key(k) => key::Key::from_event(k).into_iter().map(Event::Key).collect(),
                event::Event::Paste(s) => vec![Event::Paste(s)],
                event::Event::Resize(w, h) => vec![Event::Resize(w, h)],
                _ => continue,
            };
            for ev in events {
                if tx.send(ev).is_err() {
                    return;
                }
            }
        }
    });

    let mut out = BufWriter::new(io::stdout());
    let mut prev: Option<Frame> = None;
    let result = loop {
        let frame = render::render(ed);
        if let Err(e) = emit(&mut out, &frame, prev.as_ref()) {
            break Err(e);
        }
        prev = Some(frame);

        // While a command runs, wake up regularly to update its timer.
        let ev = if ed.job.as_ref().is_some_and(|j| j.running()) {
            match rx.recv_timeout(std::time::Duration::from_millis(500)) {
                Ok(ev) => ev,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
            }
        } else {
            let Ok(ev) = rx.recv() else { break Ok(()) };
            ev
        };
        ed.handle(ev);
        // Drain whatever else is queued before drawing again.
        while let Ok(ev) = rx.try_recv() {
            ed.handle(ev);
        }
        for effect in std::mem::take(&mut ed.effects) {
            match effect {
                Effect::Suspend => {
                    leave_terminal();
                    // SAFETY: raise only sends a signal to this process.
                    unsafe { libc::raise(libc::SIGTSTP) };
                    enter_terminal()?;
                    if let Ok((w, h)) = terminal::size() {
                        ed.handle(Event::Resize(w, h));
                    }
                    prev = None;
                }
            }
        }
        if ed.quit {
            break Ok(());
        }
    };
    leave_terminal();
    result
}

fn apply_style(out: &mut impl Write, s: Style) -> io::Result<()> {
    queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
    // Cells with no colour of their own get the scheme's Normal colours.
    queue!(out, SetForegroundColor(Color::AnsiValue(s.fg.unwrap_or(render::NORMAL_FG))))?;
    queue!(out, SetBackgroundColor(Color::AnsiValue(s.bg.unwrap_or(render::NORMAL_BG))))?;
    if s.bold {
        queue!(out, SetAttribute(Attribute::Bold))?;
    }
    Ok(())
}

/// Write a frame, skipping rows that match the previous one.
fn emit(out: &mut impl Write, f: &Frame, prev: Option<&Frame>) -> io::Result<()> {
    queue!(out, BeginSynchronizedUpdate, Hide)?;
    let prev = prev.filter(|p| p.w == f.w && p.h == f.h);
    for y in 0..f.h {
        let row = f.row(y);
        if prev.is_some_and(|p| p.row(y) == row) {
            continue;
        }
        queue!(out, MoveTo(0, y as u16))?;
        let mut style = None;
        for cell in row {
            if cell.ch == '\0' {
                continue;
            }
            if style != Some(cell.style) {
                apply_style(out, cell.style)?;
                style = Some(cell.style);
            }
            queue!(out, Print(cell.ch))?;
        }
    }
    queue!(out, SetAttribute(Attribute::Reset), ResetColor)?;
    if let Some((x, y)) = f.cursor {
        let shape = match f.shape {
            CursorShape::Block => SetCursorStyle::SteadyBlock,
            CursorShape::Bar => SetCursorStyle::SteadyBar,
        };
        queue!(out, MoveTo(x, y), shape, Show)?;
    }
    queue!(out, EndSynchronizedUpdate)?;
    out.flush()
}
