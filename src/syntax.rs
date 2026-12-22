//! Syntax highlighting with tree-sitter. Each buffer in a known language
//! keeps a parse tree that is updated as the text changes; the renderer
//! asks for the colours of the lines on screen.

use crate::buffer::Buffer;
use crate::render::Style;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use tree_sitter::{InputEdit, Language, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

pub struct Lang {
    pub name: &'static str,
    language: Language,
    query: Query,
    /// Style for each capture in the query, by capture index.
    styles: Vec<Option<Style>>,
}

// The palette of the `jared` vim colourscheme (a Tomorrow Night variant),
// as the 256-colour numbers that scheme picks in a terminal.
const COMMENT: u8 = 245;
const COMMENT_BG: u8 = 236;
const RED: u8 = 167;
const ORANGE: u8 = 173;
const YELLOW: u8 = 222;
const GREEN: u8 = 114;
const AQUA: u8 = 109;
const BLUE: u8 = 75;
const PURPLE: u8 = 139;

/// Highlight names and their colours, following the scheme's groups:
/// Constant and Keyword orange, String green, Function and Type blue,
/// PreProc purple, Operator aqua, Special left plain.
const THEME: &[(&str, Option<u8>)] = &[
    ("comment", Some(COMMENT)),
    ("string.escape", None),
    ("string.special.key", None),
    ("string", Some(GREEN)),
    ("character", Some(GREEN)),
    ("escape", None),
    ("number", Some(ORANGE)),
    ("float", Some(ORANGE)),
    ("boolean", Some(ORANGE)),
    ("constant", Some(ORANGE)),
    ("keyword", Some(PURPLE)),
    ("conditional", Some(PURPLE)),
    ("repeat", Some(PURPLE)),
    ("include", Some(PURPLE)),
    ("exception", Some(PURPLE)),
    ("function.macro", Some(PURPLE)),
    ("function", Some(BLUE)),
    ("method", Some(BLUE)),
    ("constructor", Some(BLUE)),
    ("type", Some(BLUE)),
    ("variable.builtin", Some(ORANGE)),
    ("operator", Some(AQUA)),
    ("attribute", Some(PURPLE)),
    ("label", Some(PURPLE)),
    ("tag", Some(RED)),
    ("module", Some(BLUE)),
    ("namespace", Some(BLUE)),
];

/// Where the scheme treats one language differently: vim's Rust syntax
/// uses the Keyword group, C types are yellow, TOML keys are red.
const PER_LANGUAGE: &[(&str, &str, u8)] =
    &[("rust", "keyword", ORANGE), ("c", "type", YELLOW), ("toml", "property", RED)];

/// Colour for a highlight name such as `function.method`. More specific
/// names are tried first, then their parents.
fn theme(lang: &str, name: &str) -> Option<Style> {
    let mut name = name;
    loop {
        let own = PER_LANGUAGE.iter().find(|(l, n, _)| *l == lang && *n == name).map(|&(_, _, c)| Some(c));
        if let Some(fg) = own.or_else(|| THEME.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)) {
            // Comments sit on a slightly lighter background.
            let bg = (name == "comment").then_some(COMMENT_BG);
            return Some(Style { fg, bg, bold: false, rgb: (None, None), underline: false });
        }
        name = &name[..name.rfind('.')?];
    }
}

fn lang(name: &'static str, language: Language, highlights: &str) -> Option<Lang> {
    let query = Query::new(&language, highlights).ok()?;
    let styles = query.capture_names().iter().map(|n| theme(name, n)).collect();
    Some(Lang { name, language, query, styles })
}

/// Each grammar is built the first time a file needs it; compiling the
/// highlight queries for all of them up front would slow every start.
macro_rules! langs {
    ($($name:literal => $language:expr, $query:expr;)*) => {
        fn by_name(name: &str) -> Option<&'static Lang> {
            match name {
                $($name => {
                    static LANG: LazyLock<Option<Lang>> = LazyLock::new(|| lang($name, $language.into(), $query));
                    LANG.as_ref()
                })*
                _ => None,
            }
        }
    };
}

langs! {
    "rust" => tree_sitter_rust::LANGUAGE, tree_sitter_rust::HIGHLIGHTS_QUERY;
    "python" => tree_sitter_python::LANGUAGE, tree_sitter_python::HIGHLIGHTS_QUERY;
    "go" => tree_sitter_go::LANGUAGE, tree_sitter_go::HIGHLIGHTS_QUERY;
    "haskell" => tree_sitter_haskell::LANGUAGE, tree_sitter_haskell::HIGHLIGHTS_QUERY;
    "c" => tree_sitter_c::LANGUAGE, tree_sitter_c::HIGHLIGHT_QUERY;
    "javascript" => tree_sitter_javascript::LANGUAGE, tree_sitter_javascript::HIGHLIGHT_QUERY;
    "bash" => tree_sitter_bash::LANGUAGE, tree_sitter_bash::HIGHLIGHT_QUERY;
    "json" => tree_sitter_json::LANGUAGE, tree_sitter_json::HIGHLIGHTS_QUERY;
    "toml" => tree_sitter_toml_ng::LANGUAGE, tree_sitter_toml_ng::HIGHLIGHTS_QUERY;
}

/// The language for a file, going by its name and then its first line.
pub fn detect(path: &Path, first_line: &str) -> Option<&'static Lang> {
    let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let name = match (ext, file) {
        ("rs", _) => "rust",
        ("py" | "pyi", _) => "python",
        ("go", _) => "go",
        ("hs", _) => "haskell",
        ("c" | "h", _) => "c",
        ("js" | "mjs" | "cjs" | "jsx", _) => "javascript",
        ("sh" | "bash", _) | (_, ".bashrc" | ".bash_profile" | ".profile") => "bash",
        ("json", _) => "json",
        ("toml", _) | (_, "Cargo.lock") => "toml",
        _ => {
            // No telling name: try the `#!` line.
            let shebang = first_line.strip_prefix("#!")?;
            let program = shebang.split(['/', ' ']).rfind(|w| !w.is_empty() && !w.starts_with('-'))?;
            match program {
                "sh" | "bash" | "dash" | "zsh" => "bash",
                p if p.starts_with("python") => "python",
                "node" => "javascript",
                _ => return None,
            }
        }
    };
    by_name(name)
}

pub struct Syntax {
    pub lang: &'static Lang,
    parser: Parser,
    tree: Option<Tree>,
    /// The text the tree was parsed from.
    text: String,
    version: Option<u64>,
}

/// A coloured stretch of one line, in bytes from the start of that line.
pub type Span = (Range<usize>, Style);

fn point_at(text: &str, byte: usize) -> Point {
    let before = &text.as_bytes()[..byte];
    let row = before.iter().filter(|&&b| b == b'\n').count();
    let column = before.iter().rev().take_while(|&&b| b != b'\n').count();
    Point { row, column }
}

impl Syntax {
    pub fn new(lang: &'static Lang) -> Option<Syntax> {
        let mut parser = Parser::new();
        parser.set_language(&lang.language).ok()?;
        Some(Syntax { lang, parser, tree: None, text: String::new(), version: None })
    }

    /// Parse `new`, reusing the old tree outside the part that changed.
    fn update(&mut self, new: String, version: u64) {
        if self.version == Some(version) {
            return;
        }
        if let Some(tree) = &mut self.tree {
            // Describe the change as one edit: everything between the
            // common start and the common end of old and new text.
            let (old, new_b) = (self.text.as_bytes(), new.as_bytes());
            let mut start = old.iter().zip(new_b).take_while(|(a, b)| a == b).count();
            while !self.text.is_char_boundary(start) || !new.is_char_boundary(start) {
                start -= 1;
            }
            let max_tail = old.len().min(new_b.len()) - start;
            let mut tail = old.iter().rev().zip(new_b.iter().rev()).take(max_tail).take_while(|(a, b)| a == b).count();
            while !self.text.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new_b.len() - tail) {
                tail -= 1;
            }
            let (old_end, new_end) = (old.len() - tail, new_b.len() - tail);
            tree.edit(&InputEdit {
                start_byte: start,
                old_end_byte: old_end,
                new_end_byte: new_end,
                start_position: point_at(&self.text, start),
                old_end_position: point_at(&self.text, old_end),
                new_end_position: point_at(&new, new_end),
            });
        }
        self.tree = self.parser.parse(&new, self.tree.as_ref());
        self.text = new;
        self.version = Some(version);
    }

    /// Colours for lines `first..=last`, one list per line. Later spans
    /// in a list paint over earlier ones.
    pub fn spans(&self, first: usize, last: usize) -> Vec<Vec<Span>> {
        let count = last + 1 - first;
        let mut out: Vec<Vec<Span>> = vec![Vec::new(); count];
        let Some(tree) = &self.tree else { return out };
        // Byte offsets of the start of each wanted line, plus the end.
        let mut starts = Vec::with_capacity(count + 1);
        let mut line = 0;
        if first == 0 {
            starts.push(0);
        }
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                line += 1;
                if line >= first && line <= last + 1 {
                    starts.push(i + 1);
                }
                if line > last {
                    break;
                }
            }
        }
        if starts.len() < 2 {
            return out;
        }
        let range = starts[0]..*starts.last().unwrap();

        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(range.clone());
        let mut found: Vec<(Range<usize>, usize, Style)> = Vec::new();
        let mut matches = cursor.matches(&self.lang.query, tree.root_node(), self.text.as_bytes());
        while let Some(m) = matches.next() {
            for cap in m.captures() {
                if let Some(style) = self.lang.styles[cap.index as usize] {
                    found.push((cap.node.byte_range(), m.pattern_index, style));
                }
            }
        }
        // Paint big nodes first so what is inside them shows through, and
        // let a later pattern win on the same node.
        found.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.start.cmp(&b.0.start)).then(a.1.cmp(&b.1)));
        for (bytes, _, style) in found {
            let (s, e) = (bytes.start.max(range.start), bytes.end.min(range.end));
            if s >= e {
                continue;
            }
            // Split across the lines it covers.
            let mut row = starts.partition_point(|&st| st <= s) - 1;
            while row < count && row + 1 < starts.len() && starts[row] < e {
                let line_start = starts[row];
                let line_end = starts[row + 1];
                out[row].push((s.max(line_start) - line_start..e.min(line_end) - line_start, style));
                row += 1;
            }
        }
        out
    }
}

impl Buffer {
    /// Pick the language from the file name, or drop highlighting.
    pub fn detect_syntax(&mut self) {
        let first = self.line_string(0);
        let lang = self.path.as_deref().and_then(|p| detect(p, &first));
        let same = match (&self.syntax, lang) {
            (Some(s), Some(l)) => std::ptr::eq(s.lang, l),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.syntax = lang.and_then(Syntax::new);
        }
    }

    /// Reparse if the text changed since the last parse.
    pub fn update_syntax(&mut self) {
        let version = self.version;
        if let Some(s) = &mut self.syntax
            && s.version != Some(version)
        {
            s.update(self.rope.to_string(), version);
        }
    }
}
