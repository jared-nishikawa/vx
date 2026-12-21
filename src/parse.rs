//! Turns pending keys into a command. The parser is stateless: it is run
//! over the whole pending key list each time a key arrives.

use crate::key::Key;
use crate::text::TextObj;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VKind {
    Char,
    Line,
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Down,
    Up,
    LineStart,
    FirstNonBlank,
    LineEnd,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    /// End of the word under the cursor; what `cw` really means.
    WordEndHere(bool),
    FileStart,
    FileEnd,
    Find { ch: char, fwd: bool, till: bool },
    RepeatFind { reverse: bool },
    MatchBracket,
    ParaFwd,
    ParaBack,
    ScreenTop,
    ScreenMiddle,
    ScreenBottom,
    SearchNext { reverse: bool },
    SearchWord { fwd: bool },
    Column,
    /// `_`, `+`, `-`: first non-blank of a line relative to this one.
    LineOffset(i8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Dedent,
    Upper,
    Lower,
    ToggleCase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obj {
    Motion(Motion),
    Text(TextObj, bool),
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    HalfDown,
    HalfUp,
    PageDown,
    PageUp,
    LineDown,
    LineUp,
    Center,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Esc,
    Move(Motion),
    Op(Op, Obj),
    Insert,
    /// `R`: typing overwrites what is there.
    Overwrite,
    Append,
    InsertStart,
    AppendEnd,
    OpenBelow,
    OpenAbove,
    Paste { before: bool },
    Replace(char),
    Join,
    ToggleCase,
    Undo,
    Redo,
    Repeat,
    Visual(VKind),
    Reselect,
    CmdLine,
    Search { fwd: bool },
    Scroll(Scroll),
    ClearSearch,
    NextBuf,
    PrevBuf,
    /// Jump to the buffer with this number in the bar, counted from one.
    GotoBuf(usize),
    CloseBuf,
    ToggleTree,
    /// Grep for the word under the cursor.
    GrepWord,
    /// Language server: go to definition, list references, describe
    /// what is under the cursor, ask for a new name.
    Definition,
    References,
    Hover,
    RenameAsk,
    /// Back to where the last jump to a definition came from.
    Back,
    /// Next or previous reported problem in this file.
    Diag(bool),
    /// All reported problems onto the jump list.
    DiagList,
    /// Next or previous git hunk.
    Hunk(bool),
    HunkPreview,
    /// `!`: prompt for a shell command.
    Shell,
    ShowOutput,
    Rerun,
    /// Next or previous place in the jump list.
    Jump(bool),
    Pick(crate::picker::PickKind),
    /// Move focus on through the splits and the file tree.
    CycleFocus,
    Split(crate::layout::Dir),
    /// A `Ctrl-w` window command.
    Win(Key),
    Date,
    Suspend,
    WriteQuit,
    FileInfo,
    // Visual mode only.
    VSwap,
    VSwapH,
    /// The bool is the uppercase form (`D`, `Y`, `C`…): whole lines, or to
    /// the end of each line in a block.
    VOp(Op, bool),
    VInsert,
    VAppend,
    VReplace(char),
    VPaste,
    VJoin,
    VSelect(TextObj, bool),
}

impl Kind {
    /// Whether `.` should repeat this command.
    pub fn is_change(&self) -> bool {
        match self {
            Kind::Op(op, _) | Kind::VOp(op, _) => *op != Op::Yank,
            Kind::Insert
            | Kind::Overwrite
            | Kind::Append
            | Kind::InsertStart
            | Kind::AppendEnd
            | Kind::OpenBelow
            | Kind::OpenAbove
            | Kind::Paste { .. }
            | Kind::Replace(_)
            | Kind::Join
            | Kind::ToggleCase
            | Kind::Date
            | Kind::VInsert
            | Kind::VAppend
            | Kind::VReplace(_)
            | Kind::VPaste
            | Kind::VJoin => true,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub reg: Option<char>,
    pub count: Option<usize>,
    pub kind: Kind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Done(Cmd),
    More,
    Bad,
}

enum Step<T> {
    Done(T),
    More,
    Bad,
}

const MAX_COUNT: usize = 1_000_000;

fn count(keys: &[Key], mut i: usize) -> (Option<usize>, usize) {
    let mut n: Option<usize> = None;
    while let Some(Key::Char(c)) = keys.get(i) {
        match c.to_digit(10) {
            Some(d) if d != 0 || n.is_some() => {
                n = Some((n.unwrap_or(0) * 10 + d as usize).min(MAX_COUNT));
                i += 1;
            }
            _ => break,
        }
    }
    (n, i)
}

fn mul(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (None, None) => None,
        _ => Some((a.unwrap_or(1) * b.unwrap_or(1)).min(MAX_COUNT)),
    }
}

fn operator(keys: &[Key]) -> Option<(Op, usize)> {
    match keys.first()? {
        Key::Char('d') => Some((Op::Delete, 1)),
        Key::Char('c') => Some((Op::Change, 1)),
        Key::Char('y') => Some((Op::Yank, 1)),
        Key::Char('>') => Some((Op::Indent, 1)),
        Key::Char('<') => Some((Op::Dedent, 1)),
        Key::Char('g') => match keys.get(1)? {
            Key::Char('u') => Some((Op::Lower, 2)),
            Key::Char('U') => Some((Op::Upper, 2)),
            Key::Char('~') => Some((Op::ToggleCase, 2)),
            _ => None,
        },
        _ => None,
    }
}

fn text_obj(c: char) -> Option<TextObj> {
    Some(match c {
        'w' => TextObj::Word { big: false },
        'W' => TextObj::Word { big: true },
        'p' => TextObj::Paragraph,
        '(' | ')' | 'b' => TextObj::Pair('(', ')'),
        '[' | ']' => TextObj::Pair('[', ']'),
        '{' | '}' | 'B' => TextObj::Pair('{', '}'),
        '<' | '>' => TextObj::Pair('<', '>'),
        '"' | '\'' | '`' => TextObj::Quote(c),
        _ => return None,
    })
}

fn motion(keys: &[Key]) -> Step<Motion> {
    use Motion::*;
    let Some(&k) = keys.first() else { return Step::More };
    Step::Done(match k {
        Key::Backspace => Left,
        Key::Home => LineStart,
        Key::End => LineEnd,
        Key::Enter => LineOffset(1),
        Key::Ctrl('n') | Key::Ctrl('j') => Down,
        Key::Ctrl('p') => Up,
        Key::Char(c) => match c {
            'h' => Left,
            'l' => Right,
            'j' => Down,
            'k' => Up,
            '0' => LineStart,
            '^' => FirstNonBlank,
            '$' => LineEnd,
            'w' => WordFwd(false),
            'W' => WordFwd(true),
            'b' => WordBack(false),
            'B' => WordBack(true),
            'e' => WordEnd(false),
            'E' => WordEnd(true),
            'G' => FileEnd,
            '%' => MatchBracket,
            '{' => ParaBack,
            '}' => ParaFwd,
            'H' => ScreenTop,
            'M' => ScreenMiddle,
            'L' => ScreenBottom,
            'n' => SearchNext { reverse: false },
            'N' => SearchNext { reverse: true },
            '*' => SearchWord { fwd: true },
            '#' => SearchWord { fwd: false },
            '|' => Column,
            '_' => LineOffset(0),
            '+' => LineOffset(1),
            '-' => LineOffset(-1),
            ';' => RepeatFind { reverse: false },
            ',' => RepeatFind { reverse: true },
            'f' | 'F' | 't' | 'T' => {
                let ch = match keys.get(1) {
                    None => return Step::More,
                    Some(Key::Char(ch)) => *ch,
                    Some(Key::Tab) => '\t',
                    Some(_) => return Step::Bad,
                };
                Find { ch, fwd: c == 'f' || c == 't', till: c == 't' || c == 'T' }
            }
            'g' => match keys.get(1) {
                None => return Step::More,
                Some(Key::Char('g')) => FileStart,
                Some(Key::Char('e')) => WordEndBack(false),
                Some(Key::Char('E')) => WordEndBack(true),
                Some(Key::Char('j')) => Down,
                Some(Key::Char('k')) => Up,
                Some(_) => return Step::Bad,
            },
            _ => return Step::Bad,
        },
        _ => return Step::Bad,
    })
}

fn scroll(keys: &[Key]) -> Step<Scroll> {
    Step::Done(match keys[0] {
        Key::Ctrl('d') => Scroll::HalfDown,
        Key::Ctrl('u') => Scroll::HalfUp,
        Key::Ctrl('f') | Key::PageDown => Scroll::PageDown,
        Key::Ctrl('b') | Key::PageUp => Scroll::PageUp,
        Key::Ctrl('e') => Scroll::LineDown,
        Key::Ctrl('y') => Scroll::LineUp,
        Key::Char('z') => match keys.get(1) {
            None => return Step::More,
            Some(Key::Char('z')) | Some(Key::Char('.')) => Scroll::Center,
            Some(Key::Char('t')) | Some(Key::Enter) => Scroll::Top,
            Some(Key::Char('b')) | Some(Key::Char('-')) => Scroll::Bottom,
            Some(_) => return Step::Bad,
        },
        _ => return Step::Bad,
    })
}

pub fn parse(keys: &[Key], visual: bool) -> Parsed {
    let mut i = 0;
    let mut reg = None;
    if keys.first() == Some(&Key::Char('"')) {
        match keys.get(1) {
            None => return Parsed::More,
            Some(Key::Char(c)) => {
                reg = Some(*c);
                i = 2;
            }
            Some(_) => return Parsed::Bad,
        }
    }
    let (c1, ni) = count(keys, i);
    i = ni;
    let Some(&k) = keys.get(i) else { return Parsed::More };
    let rest = &keys[i..];
    let done = |count: Option<usize>, kind: Kind| Parsed::Done(Cmd { reg, count, kind });

    if matches!(k, Key::Esc | Key::Ctrl('c')) {
        return done(None, Kind::Esc);
    }
    match scroll(rest) {
        Step::Done(s) => return done(c1, Kind::Scroll(s)),
        Step::More => return Parsed::More,
        Step::Bad => {}
    }

    let kind = if visual { visual_kind(rest) } else { normal_kind(rest) };
    match kind {
        Step::Done(kind) => return done(c1, kind),
        Step::More => return Parsed::More,
        Step::Bad => {}
    }

    if !visual
        && let Some((op, used)) = operator(rest) {
            let j = i + used;
            let (c2, j) = count(keys, j);
            let total = mul(c1, c2);
            let Some(&k2) = keys.get(j) else { return Parsed::More };
            if k2 == keys[i + used - 1] {
                return done(total, Kind::Op(op, Obj::Lines));
            }
            if let Key::Char(c @ ('i' | 'a')) = k2 {
                return match keys.get(j + 1) {
                    None => Parsed::More,
                    Some(Key::Char(t)) => match text_obj(*t) {
                        Some(obj) => done(total, Kind::Op(op, Obj::Text(obj, c == 'a'))),
                        None => Parsed::Bad,
                    },
                    Some(_) => Parsed::Bad,
                };
            }
            return match motion(&keys[j..]) {
                Step::Done(m) => done(total, Kind::Op(op, Obj::Motion(m))),
                Step::More => Parsed::More,
                Step::Bad => Parsed::Bad,
            };
        }

    match motion(rest) {
        Step::Done(m) => done(c1, Kind::Move(m)),
        Step::More => Parsed::More,
        Step::Bad => Parsed::Bad,
    }
}

fn normal_kind(keys: &[Key]) -> Step<Kind> {
    use Motion::*;
    let second = keys.get(1);
    Step::Done(match keys[0] {
        Key::F(3) => Kind::Date,
        Key::Ctrl('r') => Kind::Redo,
        Key::Ctrl('v') => Kind::Visual(VKind::Block),
        Key::Ctrl('z') => Kind::Suspend,
        Key::Ctrl('g') => Kind::FileInfo,
        Key::Ctrl('w') => match second {
            None => return Step::More,
            Some(k) => Kind::Win(*k),
        },
        Key::Delete => Kind::Op(Op::Delete, Obj::Motion(Right)),
        Key::Ctrl('o') => Kind::Back,
        Key::F(2) => Kind::RenameAsk,
        Key::Char(c) => match c {
            'K' => Kind::Hover,
            'i' => Kind::Insert,
            'R' => Kind::Overwrite,
            'a' => Kind::Append,
            'I' => Kind::InsertStart,
            'A' => Kind::AppendEnd,
            'o' => Kind::OpenBelow,
            'O' => Kind::OpenAbove,
            'x' => Kind::Op(Op::Delete, Obj::Motion(Right)),
            'X' => Kind::Op(Op::Delete, Obj::Motion(Left)),
            'D' => Kind::Op(Op::Delete, Obj::Motion(LineEnd)),
            'C' => Kind::Op(Op::Change, Obj::Motion(LineEnd)),
            'Y' => Kind::Op(Op::Yank, Obj::Lines),
            's' => Kind::Op(Op::Change, Obj::Motion(Right)),
            'S' => Kind::Op(Op::Change, Obj::Lines),
            'p' => Kind::Paste { before: false },
            'P' => Kind::Paste { before: true },
            'J' => Kind::Join,
            '~' => Kind::ToggleCase,
            'u' => Kind::Undo,
            '.' => Kind::Repeat,
            'v' => Kind::Visual(VKind::Char),
            'V' => Kind::Visual(VKind::Line),
            ':' => Kind::CmdLine,
            '!' => Kind::Shell,
            ']' | '[' => match second {
                None => return Step::More,
                Some(Key::Char('c')) => Kind::Hunk(c == ']'),
                Some(Key::Char('d')) => Kind::Diag(c == ']'),
                Some(_) => return Step::Bad,
            },
            '/' => Kind::Search { fwd: true },
            '?' => Kind::Search { fwd: false },
            'r' => match second {
                None => return Step::More,
                Some(Key::Char(ch)) => Kind::Replace(*ch),
                Some(_) => return Step::Bad,
            },
            'g' => match second {
                Some(Key::Char('v')) => Kind::Reselect,
                Some(Key::Char('d')) => Kind::Definition,
                Some(Key::Char('r')) => Kind::References,
                Some(Key::Char('J')) => Kind::Join,
                _ => return Step::Bad,
            },
            'Z' => match second {
                None => return Step::More,
                Some(Key::Char('Z')) => Kind::WriteQuit,
                Some(_) => return Step::Bad,
            },
            // Space is the leader key.
            ' ' => match second {
                None => return Step::More,
                Some(Key::Char(' ')) => Kind::ClearSearch,
                Some(Key::Char('n')) => Kind::NextBuf,
                Some(Key::Char('p')) => Kind::PrevBuf,
                Some(Key::Char('t')) => Kind::ToggleTree,
                Some(Key::Char('g')) => Kind::Pick(crate::picker::PickKind::Grep),
                Some(Key::Char('*')) => Kind::GrepWord,
                Some(Key::Char('h')) => Kind::HunkPreview,
                Some(Key::Char('d')) => Kind::DiagList,
                Some(Key::Char('o')) => Kind::ShowOutput,
                Some(Key::Char('r')) => Kind::Rerun,
                Some(Key::Char('j')) => Kind::Jump(true),
                Some(Key::Char('k')) => Kind::Jump(false),
                Some(Key::Char('f')) => Kind::Pick(crate::picker::PickKind::Files),
                Some(Key::Char('b')) => Kind::Pick(crate::picker::PickKind::Buffers),
                Some(Key::Char('c')) => Kind::CycleFocus,
                Some(Key::Char('v')) => Kind::Split(crate::layout::Dir::Row),
                Some(Key::Char('s')) => Kind::Split(crate::layout::Dir::Column),
                Some(Key::Char('x')) => Kind::CloseBuf,
                Some(Key::Char(d @ '1'..='9')) => Kind::GotoBuf(*d as usize - '0' as usize),
                Some(_) => return Step::Bad,
            },
            _ => return Step::Bad,
        },
        _ => return Step::Bad,
    })
}

fn visual_kind(keys: &[Key]) -> Step<Kind> {
    let second = keys.get(1);
    Step::Done(match keys[0] {
        Key::Ctrl('v') => Kind::Visual(VKind::Block),
        Key::Delete => Kind::VOp(Op::Delete, false),
        Key::Char(c) => match c {
            'v' => Kind::Visual(VKind::Char),
            'V' => Kind::Visual(VKind::Line),
            'o' => Kind::VSwap,
            'O' => Kind::VSwapH,
            'd' | 'x' => Kind::VOp(Op::Delete, false),
            'D' | 'X' => Kind::VOp(Op::Delete, true),
            'y' => Kind::VOp(Op::Yank, false),
            'Y' => Kind::VOp(Op::Yank, true),
            'c' | 's' => Kind::VOp(Op::Change, false),
            'C' | 'S' | 'R' => Kind::VOp(Op::Change, true),
            '>' => Kind::VOp(Op::Indent, false),
            '<' => Kind::VOp(Op::Dedent, false),
            '~' => Kind::VOp(Op::ToggleCase, false),
            'u' => Kind::VOp(Op::Lower, false),
            'U' => Kind::VOp(Op::Upper, false),
            'J' => Kind::VJoin,
            'p' | 'P' => Kind::VPaste,
            'I' => Kind::VInsert,
            'A' => Kind::VAppend,
            ':' => Kind::CmdLine,
            'r' => match second {
                None => return Step::More,
                Some(Key::Char(ch)) => Kind::VReplace(*ch),
                Some(_) => return Step::Bad,
            },
            'i' | 'a' => match second {
                None => return Step::More,
                Some(Key::Char(t)) => match text_obj(*t) {
                    Some(obj) => Kind::VSelect(obj, c == 'a'),
                    None => return Step::Bad,
                },
                Some(_) => return Step::Bad,
            },
            'g' => match second {
                Some(Key::Char('v')) => Kind::Reselect,
                Some(Key::Char('u')) => Kind::VOp(Op::Lower, false),
                Some(Key::Char('U')) => Kind::VOp(Op::Upper, false),
                Some(Key::Char('~')) => Kind::VOp(Op::ToggleCase, false),
                Some(Key::Char('J')) => Kind::VJoin,
                _ => return Step::Bad,
            },
            ' ' => match second {
                None => return Step::More,
                Some(Key::Char(' ')) => Kind::ClearSearch,
                Some(_) => return Step::Bad,
            },
            _ => return Step::Bad,
        },
        _ => return Step::Bad,
    })
}
