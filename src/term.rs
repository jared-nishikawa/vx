//! The terminal pane: a real shell on a pseudo-terminal, shown in a
//! panel at the bottom. `alacritty_terminal` owns the pty and turns the
//! shell's output into a grid of cells; this module feeds it keys and
//! hands the grid to the renderer.

use crate::editor::{Editor, Event};
use crate::key::Key;
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;

/// Passes what the emulator reports on to the editor's event queue,
/// tagged with which terminal it came from.
#[derive(Clone)]
pub struct Proxy(Sender<Event>, u64);

impl EventListener for Proxy {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.send(Event::Term(self.1, event));
    }
}

struct Size {
    cols: u16,
    rows: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

impl Size {
    fn window(&self) -> WindowSize {
        WindowSize { num_lines: self.rows, num_cols: self.cols, cell_width: 8, cell_height: 16 }
    }
}

/// One cell of the pane, ready to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermCell {
    pub ch: char,
    /// A 256-colour index, an exact colour, or neither for the default.
    pub fg: Paint,
    pub bg: Paint,
    pub bold: bool,
    pub underline: bool,
    /// The second half of a double-width character.
    pub spacer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Default,
    Index(u8),
    Rgb(u8, u8, u8),
}

/// What the renderer needs: the visible rows and where the cursor is.
pub struct Screen {
    pub rows: Vec<Vec<TermCell>>,
    /// Column, row and whether it is a thin bar; `None` when hidden or
    /// scrolled out of view.
    pub cursor: Option<(usize, usize, bool)>,
    /// How many lines back in the history the view is.
    pub scrolled: usize,
}

pub struct Terminal {
    pub id: u64,
    term: Arc<FairMutex<Term<Proxy>>>,
    tx: EventLoopSender,
    size: (u16, u16),
    pub title: String,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The loop ends, the pty closes and the shell gets a hangup.
        let _ = self.tx.send(Msg::Shutdown);
    }
}

impl Terminal {
    /// Start `shell` (the user's own when `None`) on a new pty.
    fn start(id: u64, events: Sender<Event>, shell: Option<(String, Vec<String>)>, cols: u16, rows: u16) -> std::io::Result<Terminal> {
        let size = Size { cols, rows };
        let proxy = Proxy(events, id);
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &size, proxy.clone())));
        // The capabilities programs may rely on are xterm's; colour depth
        // is whatever the terminal vx itself runs in says (COLORTERM).
        let env = HashMap::from([("TERM".to_string(), "xterm-256color".to_string())]);
        let options = tty::Options {
            shell: shell.map(|(program, args)| tty::Shell::new(program, args)),
            working_directory: std::env::current_dir().ok(),
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&options, size.window(), id)?;
        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let tx = event_loop.channel();
        event_loop.spawn();
        Ok(Terminal { id, term, tx, size: (cols, rows), title: String::new() })
    }

    fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.tx.send(Msg::Input(bytes.into()));
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        if self.size == (cols, rows) {
            return;
        }
        self.size = (cols, rows);
        let size = Size { cols, rows };
        self.term.lock().resize(Size { cols, rows });
        let _ = self.tx.send(Msg::Resize(size.window()));
    }

    fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// The visible part of the grid.
    pub fn screen(&self) -> Screen {
        let term = self.term.lock();
        let content = term.renderable_content();
        let (cols, rows) = (term.columns(), term.screen_lines());
        let blank = TermCell { ch: ' ', fg: Paint::Default, bg: Paint::Default, bold: false, underline: false, spacer: false };
        let mut out = vec![vec![blank; cols]; rows];
        let offset = content.display_offset as i32;
        for cell in content.display_iter {
            let (row, col) = ((cell.point.line.0 + offset) as usize, cell.point.column.0);
            let Some(slot) = out.get_mut(row).and_then(|r| r.get_mut(col)) else { continue };
            let flags = cell.flags;
            let (mut fg, mut bg) = (paint(cell.fg), paint(cell.bg));
            if flags.contains(Flags::INVERSE) {
                // The defaults have to become real colours to swap.
                let solid = |p: Paint, default: u8| if p == Paint::Default { Paint::Index(default) } else { p };
                (fg, bg) = (solid(bg, crate::render::NORMAL_BG), solid(fg, crate::render::NORMAL_FG));
            }
            *slot = TermCell {
                ch: if flags.contains(Flags::HIDDEN) || cell.c == '\0' { ' ' } else { cell.c },
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
            };
        }
        let at = content.cursor.point;
        let row = at.line.0 + offset;
        let cursor = (content.cursor.shape != CursorShape::Hidden && row >= 0 && (row as usize) < rows)
            .then(|| (at.column.0, row as usize, content.cursor.shape == CursorShape::Beam));
        Screen { rows: out, cursor, scrolled: content.display_offset }
    }

    /// The screen as plain text, one string per row.
    #[cfg(test)]
    pub fn text(&self) -> Vec<String> {
        let rows = self.screen().rows;
        rows.iter().map(|r| r.iter().filter(|c| !c.spacer).map(|c| c.ch).collect::<String>().trim_end().to_string()).collect()
    }
}

fn paint(c: Color) -> Paint {
    match c {
        Color::Spec(Rgb { r, g, b }) => Paint::Rgb(r, g, b),
        Color::Indexed(i) => Paint::Index(i),
        Color::Named(n) => match n as usize {
            i @ 0..=15 => Paint::Index(i as u8),
            // The dim colours sit after foreground, background and cursor.
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                Paint::Index((i - NamedColor::DimBlack as usize) as u8)
            }
            _ => Paint::Default,
        },
    }
}

/// The colour a 256-colour index stands for in xterm's default palette,
/// for programs that ask what the colours are.
fn palette(i: u8) -> Rgb {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let (r, g, b) = match i {
        0..=15 => BASE[i as usize],
        16..=231 => {
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n };
            let n = i - 16;
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        _ => {
            let v = 8 + 10 * (i - 232);
            (v, v, v)
        }
    };
    Rgb { r, g, b }
}

/// The bytes a terminal sends for a key.
pub fn encode(key: Key, app_cursor: bool) -> Vec<u8> {
    // Arrows and Home/End change their prefix when a full-screen program
    // has asked for "application" cursor keys.
    let arrow = |c: char| format!("\x1b{}{c}", if app_cursor { 'O' } else { '[' }).into_bytes();
    match key {
        Key::Char(c) => c.to_string().into_bytes(),
        Key::Ctrl(c) => match c {
            ' ' | '@' => vec![0],
            'a'..='z' => vec![c as u8 - b'a' + 1],
            '\\' => vec![0x1c],
            ']' => vec![0x1d],
            '^' => vec![0x1e],
            '_' => vec![0x1f],
            _ => Vec::new(),
        },
        Key::Esc => vec![0x1b],
        Key::Enter => vec![b'\r'],
        Key::Tab => vec![b'\t'],
        Key::BackTab => b"\x1b[Z".to_vec(),
        Key::Backspace => vec![0x7f],
        Key::Delete => b"\x1b[3~".to_vec(),
        Key::Up => arrow('A'),
        Key::Down => arrow('B'),
        Key::Right => arrow('C'),
        Key::Left => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::PageUp => b"\x1b[5~".to_vec(),
        Key::PageDown => b"\x1b[6~".to_vec(),
        Key::F(n @ 1..=4) => vec![0x1b, b'O', b'P' + n - 1],
        Key::F(n @ 5..=12) => {
            let code = [15, 17, 18, 19, 20, 21, 23, 24][n as usize - 5];
            format!("\x1b[{code}~").into_bytes()
        }
        Key::F(_) => Vec::new(),
    }
}

impl Editor {
    /// Columns and rows the pane's grid gets: the full width and half of
    /// the screen, under a one-row title.
    pub fn term_size(&self) -> (u16, u16) {
        let (w, h) = self.size;
        (w.max(2), (h.saturating_sub(2) / 2).max(3))
    }

    /// `:term` and `<leader>o`: show the terminal, starting a shell if
    /// none is running. The same keys are not available inside it, where
    /// everything typed belongs to the shell; `Ctrl-\` hides it.
    pub fn open_terminal(&mut self, shell: Option<(String, Vec<String>)>) {
        if self.terminal.is_none() {
            let Some(events) = self.events.clone() else { return self.error("A terminal cannot run here") };
            let (cols, rows) = self.term_size();
            self.term_seq += 1;
            match Terminal::start(self.term_seq, events, shell, cols, rows) {
                Ok(t) => self.terminal = Some(t),
                Err(e) => return self.error(format!("Cannot start a shell: {e}")),
            }
        }
        self.panel = None;
        self.term_open = true;
    }

    /// Keep the grid the size of the pane.
    pub fn term_resize(&mut self) {
        let (cols, rows) = self.term_size();
        if let Some(t) = &mut self.terminal {
            t.resize(cols, rows);
        }
    }

    /// A key while the pane has focus.
    pub fn term_key(&mut self, key: Key) {
        let Some(t) = &self.terminal else {
            self.term_open = false;
            return;
        };
        if key == Key::Ctrl('\\') {
            self.term_open = false;
            // What was run may have changed files or git's state.
            self.check_files();
            self.refresh_git();
            self.refresh_tree();
            return;
        }
        let mode = t.mode();
        // At a shell prompt the page keys look back through the output;
        // a full-screen program gets them itself.
        if !mode.contains(TermMode::ALT_SCREEN) && matches!(key, Key::PageUp | Key::PageDown) {
            let scroll = if key == Key::PageUp { Scroll::PageUp } else { Scroll::PageDown };
            t.term.lock().scroll_display(scroll);
            return;
        }
        t.term.lock().scroll_display(Scroll::Bottom);
        t.write(encode(key, mode.contains(TermMode::APP_CURSOR)));
    }

    pub fn term_paste(&mut self, text: &str) {
        let Some(t) = &self.terminal else { return };
        t.term.lock().scroll_display(Scroll::Bottom);
        let bytes = if t.mode().contains(TermMode::BRACKETED_PASTE) {
            // The text must not be able to end the paste itself.
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
        } else {
            text.replace('\n', "\r").into_bytes()
        };
        t.write(bytes);
    }

    /// Something the emulator reported. New output needs no handling:
    /// the next frame reads the grid.
    pub fn term_event(&mut self, id: u64, event: TermEvent) {
        let Some(t) = self.terminal.as_mut().filter(|t| t.id == id) else { return };
        match event {
            TermEvent::Title(title) => t.title = title,
            TermEvent::ResetTitle => t.title.clear(),
            // Answers to questions programs ask the terminal.
            TermEvent::PtyWrite(text) => t.write(text.into_bytes()),
            TermEvent::TextAreaSizeRequest(format) => {
                let size = Size { cols: t.size.0, rows: t.size.1 };
                t.write(format(size.window()).into_bytes());
            }
            TermEvent::ColorRequest(index, format) => {
                let rgb = match index {
                    0..=255 => palette(index as u8),
                    i if i == NamedColor::Background as usize => palette(crate::render::NORMAL_BG),
                    _ => palette(crate::render::NORMAL_FG),
                };
                t.write(format(rgb).into_bytes());
            }
            TermEvent::ChildExit(_) | TermEvent::Exit => {
                self.terminal = None;
                self.term_open = false;
                self.check_files();
                self.refresh_git();
                self.refresh_tree();
                self.info("The shell exited");
            }
            _ => {}
        }
    }
}
