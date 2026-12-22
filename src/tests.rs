//! Behaviour tests: feed vim keys to an editor and check the text.

use crate::buffer::Pos;
use crate::editor::{Editor, Mode};
use crate::render;

fn ed(text: &str) -> Editor {
    Editor::with_text(text)
}

fn text(e: &Editor) -> String {
    let s = e.buf().rope.to_string();
    s.strip_suffix('\n').unwrap_or(&s).to_string()
}

/// Run keys on text and return the resulting text.
fn run(start: &str, keys: &str) -> String {
    let mut e = ed(start);
    e.feed(keys);
    text(&e)
}

fn cur(e: &Editor) -> (usize, usize) {
    let p = e.cur();
    (p.line, p.col)
}

fn at(start: &str, keys: &str) -> (usize, usize) {
    let mut e = ed(start);
    e.feed(keys);
    cur(&e)
}

// ----- motions -----------------------------------------------------------

#[test]
fn basic_motions() {
    let t = "one two three\nfour five\n\nsix";
    assert_eq!(at(t, "l"), (0, 1));
    assert_eq!(at(t, "3l"), (0, 3));
    assert_eq!(at(t, "$"), (0, 12));
    assert_eq!(at(t, "$j"), (1, 8));
    assert_eq!(at(t, "$jjj"), (3, 2));
    assert_eq!(at(t, "j"), (1, 0));
    assert_eq!(at(t, "G"), (3, 0));
    assert_eq!(at(t, "Ggg"), (0, 0));
    assert_eq!(at(t, "2G"), (1, 0));
    assert_eq!(at(t, "wwhh0"), (0, 0));
    assert_eq!(at("    indented", "$^"), (0, 4));
    assert_eq!(at("    indented", "$0"), (0, 0));
}

#[test]
fn column_is_remembered_across_short_lines() {
    let t = "a long line here\nab\nanother long line";
    assert_eq!(at(t, "8lj"), (1, 1));
    assert_eq!(at(t, "8ljj"), (2, 8));
}

#[test]
fn word_motions() {
    let t = "foo.bar baz\n\n  qux";
    assert_eq!(at(t, "w"), (0, 3));
    assert_eq!(at(t, "ww"), (0, 4));
    assert_eq!(at(t, "W"), (0, 8));
    assert_eq!(at(t, "WW"), (1, 0));
    assert_eq!(at(t, "WWW"), (2, 2));
    assert_eq!(at(t, "e"), (0, 2));
    assert_eq!(at(t, "E"), (0, 6));
    assert_eq!(at(t, "Gb"), (1, 0));
    assert_eq!(at(t, "Gbb"), (0, 8));
    assert_eq!(at(t, "GB"), (1, 0));
    assert_eq!(at(t, "$ge"), (0, 6));
    assert_eq!(at(t, "3w"), (0, 8));
}

#[test]
fn find_motions() {
    let t = "a,b,c,d";
    assert_eq!(at(t, "f,"), (0, 1));
    assert_eq!(at(t, "f,;"), (0, 3));
    assert_eq!(at(t, "f,;;,"), (0, 3));
    assert_eq!(at(t, "t,"), (0, 0));
    assert_eq!(at(t, "lt,"), (0, 2));
    assert_eq!(at(t, "lt,;"), (0, 4));
    assert_eq!(at(t, "$F,"), (0, 5));
    assert_eq!(at(t, "$T,"), (0, 6));
    assert_eq!(at(t, "2f,"), (0, 3));
    assert_eq!(at(t, "fz"), (0, 0));
}

#[test]
fn bracket_and_paragraph_motions() {
    assert_eq!(at("if (a[1]) { x }", "%"), (0, 8));
    assert_eq!(at("if (a[1]) { x }", "%%"), (0, 3));
    assert_eq!(at("{\n  (\n  )\n}", "%"), (3, 0));
    let t = "a\nb\n\nc\nd\n\ne";
    assert_eq!(at(t, "}"), (2, 0));
    assert_eq!(at(t, "}}"), (5, 0));
    assert_eq!(at(t, "}}}"), (6, 0));
    assert_eq!(at(t, "G{"), (5, 0));
    assert_eq!(at(t, "G{{"), (2, 0));
}

// ----- operators ---------------------------------------------------------

#[test]
fn delete_with_motions() {
    assert_eq!(run("one two three", "dw"), "two three");
    assert_eq!(run("one two three", "d2w"), "three");
    assert_eq!(run("one two three", "2dw"), "three");
    assert_eq!(run("one two three", "wde"), "one  three");
    assert_eq!(run("one two three", "wd$"), "one ");
    assert_eq!(run("one two three", "wD"), "one ");
    assert_eq!(run("one two three", "$d0"), "e");
    assert_eq!(run("one two three", "wdb"), "two three");
    assert_eq!(run("one two three", "x"), "ne two three");
    assert_eq!(run("one two three", "3x"), " two three");
    assert_eq!(run("one two three", "$X"), "one two thre");
    assert_eq!(run("a(b)c", "ld%"), "ac");
    assert_eq!(run("a,b,c", "dt,"), ",b,c");
    assert_eq!(run("a,b,c", "df,"), "b,c");
    assert_eq!(run("a,b,c", "dfz"), "a,b,c");
}

#[test]
fn dw_stops_at_the_end_of_the_line() {
    assert_eq!(run("one\n  two", "dw"), "\n  two");
    assert_eq!(run("one two\nthree", "wdw"), "one \nthree");
    assert_eq!(run("one two\nthree", "d3w"), "");
}

#[test]
fn linewise_operators() {
    let t = "a\nb\nc\nd";
    assert_eq!(run(t, "dd"), "b\nc\nd");
    assert_eq!(run(t, "2dd"), "c\nd");
    assert_eq!(run(t, "dj"), "c\nd");
    assert_eq!(run(t, "jdk"), "c\nd");
    assert_eq!(run(t, "jdG"), "a");
    assert_eq!(run(t, "Gdgg"), "");
    assert_eq!(run(t, "Gdd"), "a\nb\nc");
    assert_eq!(at(t, "Gdd"), (2, 0));
    assert_eq!(run(t, "ddp"), "b\na\nc\nd");
    assert_eq!(run(t, "yyjp"), "a\nb\na\nc\nd");
    assert_eq!(run(t, "yyP"), "a\na\nb\nc\nd");
    assert_eq!(run(t, "2yyGp"), "a\nb\nc\nd\na\nb");
    assert_eq!(run(t, "yy3p"), "a\na\na\na\nb\nc\nd");
}

#[test]
fn paragraph_delete_is_linewise_from_line_start() {
    assert_eq!(run("a\nb\n\nc", "d}"), "\nc");
    assert_eq!(run("ab\ncd\n\nc", "ld}"), "a\n\nc");
}

#[test]
fn change_operator() {
    assert_eq!(run("one two three", "cwfoo<Esc>"), "foo two three");
    assert_eq!(run("one two three", "wcwfoo<Esc>"), "one foo three");
    assert_eq!(run("one two three", "c2wfoo<Esc>"), "foo three");
    assert_eq!(run("a b c", "cwx<Esc>"), "x b c");
    assert_eq!(run("one two three", "wC!<Esc>"), "one !");
    assert_eq!(run("one\ntwo", "ccx<Esc>"), "x\ntwo");
    assert_eq!(run("    one\ntwo", "ccx<Esc>"), "    x\ntwo");
    assert_eq!(run("one\ntwo\nthree", "cjx<Esc>"), "x\nthree");
    assert_eq!(run("one", "sX<Esc>"), "Xne");
    assert_eq!(run("one\ntwo", "SX<Esc>"), "X\ntwo");
    assert_eq!(run("", "sX<Esc>"), "X");
}

#[test]
fn yank_and_put() {
    assert_eq!(run("one two", "ywwP"), "one one two");
    assert_eq!(run("one two", "yw$p"), "one twoone ");
    assert_eq!(run("one two", "yiwwviwp"), "one one");
    assert_eq!(run("ab", "xp"), "ba");
    assert_eq!(run("ab", "ylp"), "aab");
    assert_eq!(run("ab", "yl3p"), "aaaab");
    assert_eq!(at("one two", "wyiw0P"), (0, 2));
}

#[test]
fn registers() {
    assert_eq!(run("one two", "\"ayiww\"byiw0\"bP0\"aP"), "onetwoone two");
    // A delete does not clobber register 0.
    assert_eq!(run("one two", "yiwwdiw\"0P"), "oneone ");
    // Uppercase appends.
    assert_eq!(run("one two", "\"ayiww\"Ayiw$\"ap"), "one twoonetwo");
    // The black hole register leaves the unnamed one alone.
    assert_eq!(run("one two", "yiww\"_diwP"), "oneone ");
    // Numbered registers shift on linewise deletes.
    assert_eq!(run("a\nb\nc", "dddd\"1P\"2P"), "a\nb\nc");
}

#[test]
fn indent_and_case() {
    assert_eq!(run("a\nb", ">>"), "    a\nb");
    assert_eq!(run("a\nb", ">j"), "    a\n    b");
    assert_eq!(run("a\nb", "2>>"), "    a\n    b");
    assert_eq!(run("        a", "<<"), "    a");
    assert_eq!(run("  a", "<<"), "a");
    assert_eq!(run("a\n\nb", ">2j"), "    a\n\n    b");
    assert_eq!(run("one two", "gUiw"), "ONE two");
    assert_eq!(run("ONE two", "guu"), "one two");
    assert_eq!(run("One two", "g~~"), "oNE TWO");
    assert_eq!(run("one", "~"), "One");
    assert_eq!(run("one", "3~"), "ONE");
    assert_eq!(at("one", "~"), (0, 1));
}

#[test]
fn join_and_replace() {
    assert_eq!(run("a\n  b\nc", "J"), "a b\nc");
    assert_eq!(run("a\n  b\nc", "3J"), "a b c");
    assert_eq!(run("f(\n)", "J"), "f()");
    assert_eq!(run("a\n\nb", "J"), "a\nb");
    assert_eq!(run("abc", "rx"), "xbc");
    assert_eq!(run("abc", "2rx"), "xxc");
    assert_eq!(run("abc", "4rx"), "abc");
    assert_eq!(at("a\nb", "J"), (0, 1));
}

// ----- text objects ------------------------------------------------------

#[test]
fn word_objects() {
    assert_eq!(run("one two three", "wdiw"), "one  three");
    assert_eq!(run("one two three", "wdaw"), "one three");
    assert_eq!(run("one two three", "$daw"), "one two");
    assert_eq!(run("foo.bar baz", "diW"), " baz");
    assert_eq!(run("foo.bar baz", "diw"), ".bar baz");
    assert_eq!(run("one two", "wciwx<Esc>"), "one x");
}

#[test]
fn bracket_and_quote_objects() {
    assert_eq!(run("f(a, b)", "fadi("), "f()");
    assert_eq!(run("f(a, b)", "fada("), "f");
    assert_eq!(run("f(a, (b))", "fbdi("), "f(a, ())");
    assert_eq!(run("f(a, (b))", "fadib"), "f()");
    assert_eq!(run("x[1]", "f1ci]2<Esc>"), "x[2]");
    assert_eq!(run("say \"hi there\" now", "fhdi\""), "say \"\" now");
    assert_eq!(run("say \"hi there\" now", "fhda\""), "say now");
    assert_eq!(run("say \"hi there\" now", "ci\"x<Esc>"), "say \"x\" now");
    assert_eq!(run("a 'b' c", "di'"), "a '' c");
    assert_eq!(run("fn f() {\n    a;\n    b;\n}", "jdi{"), "fn f() {\n}");
    assert_eq!(run("fn f() {\n    a;\n    b;\n}", "jda{"), "fn f() ");
    assert_eq!(run("fn f() {\n    a;\n}", "jciBx<Esc>"), "fn f() {\n    x\n}");
}

#[test]
fn paragraph_objects() {
    let t = "a\nb\n\nc\nd";
    assert_eq!(run(t, "dip"), "\nc\nd");
    assert_eq!(run(t, "dap"), "c\nd");
    assert_eq!(run(t, "Gdip"), "a\nb\n");
    assert_eq!(run(t, "Gyipgg}p"), "a\nb\n\nc\nd\nc\nd");
}

// ----- insert mode -------------------------------------------------------

#[test]
fn insert_commands() {
    assert_eq!(run("abc", "ix<Esc>"), "xabc");
    assert_eq!(run("abc", "ax<Esc>"), "axbc");
    assert_eq!(run("  abc", "$Ix<Esc>"), "  xabc");
    assert_eq!(run("abc", "Ax<Esc>"), "abcx");
    assert_eq!(run("abc", "ox<Esc>"), "abc\nx");
    assert_eq!(run("abc", "Ox<Esc>"), "x\nabc");
    assert_eq!(run("abc", "3ix<Esc>"), "xxxabc");
    assert_eq!(run("abc", "2Axy<Esc>"), "abcxyxy");
    assert_eq!(at("abc", "Ax<Esc>"), (0, 3));
    assert_eq!(at("abc", "ix<Esc>"), (0, 0));
}

#[test]
fn jk_leaves_insert_mode() {
    let mut e = ed("abc");
    e.feed("Axjk");
    assert_eq!(e.mode, Mode::Normal);
    assert_eq!(text(&e), "abcx");
    // The escape is not part of what `.` repeats.
    e.feed(".");
    assert_eq!(text(&e), "abcxx");
    // A lone j is still a j.
    assert_eq!(run("", "ijxk<Esc>"), "jxk");
}

#[test]
fn insert_editing_keys() {
    assert_eq!(run("", "iab<BS>c<Esc>"), "ac");
    assert_eq!(run("", "ia<CR>b<Esc>"), "a\nb");
    assert_eq!(run("a\nb", "ji<BS><Esc>"), "ab");
    assert_eq!(run("", "i<Tab>a<Esc>"), "    a");
    assert_eq!(run("", "iab<Tab>c<Esc>"), "ab  c");
    assert_eq!(run("", "i<Tab><Tab><BS>a<Esc>"), "    a");
    assert_eq!(run("", "ione two<C-w>x<Esc>"), "one x");
    assert_eq!(run("", "ione two<C-u>x<Esc>"), "x");
    assert_eq!(run("ab", "i<Del><Esc>"), "b");
    assert_eq!(run("word", "yiwA <C-r>0<Esc>"), "word word");
}

#[test]
fn arrow_keys_do_nothing() {
    assert_eq!(at("ab\ncd", "<Down><Right>"), (0, 0));
    assert_eq!(run("ab", "i<Right>x<Esc>"), "xab");
}

#[test]
fn auto_indent() {
    assert_eq!(run("    a", "ob<Esc>"), "    a\n    b");
    assert_eq!(run("    a", "Ob<Esc>"), "    b\n    a");
    assert_eq!(run("", "ifn f() {<CR>x<CR>}<Esc>"), "fn f() {\n    x\n}");
    assert_eq!(run("if x {", "oy<Esc>"), "if x {\n    y");
    assert_eq!(run("", "i    a<CR>b<Esc>"), "    a\n    b");
    // Indentation that is never typed after is removed again.
    assert_eq!(run("    a", "o<Esc>"), "    a\n");
    assert_eq!(run("    a", "o<CR>b<Esc>"), "    a\n\n    b");
}

#[test]
fn f3_inserts_the_date() {
    let out = run("", "<F3>");
    assert_eq!(out.len(), 10);
    assert_eq!(out.matches('-').count(), 2);
    assert!(out.starts_with("20"));
    let out = run("", "ion <F3><Esc>");
    assert_eq!(out.len(), 13);
}

// ----- undo, redo, repeat -----------------------------------------------

#[test]
fn undo_and_redo() {
    let mut e = ed("one two");
    e.feed("dwdw");
    assert_eq!(text(&e), "");
    e.feed("u");
    assert_eq!(text(&e), "two");
    e.feed("u");
    assert_eq!(text(&e), "one two");
    assert!(!e.buf().modified());
    e.feed("<C-r>");
    assert_eq!(text(&e), "two");
    e.feed("<C-r><C-r>");
    assert_eq!(text(&e), "");
    e.feed("2u");
    assert_eq!(text(&e), "one two");
    // A new change discards the redo history.
    e.feed("xu<C-r>ix<Esc>u<C-r><C-r>");
    assert_eq!(text(&e), "xne two");
}

#[test]
fn an_insert_is_one_undo_step() {
    let mut e = ed("a");
    e.feed("ohello<CR>world<Esc>");
    assert_eq!(text(&e), "a\nhello\nworld");
    e.feed("u");
    assert_eq!(text(&e), "a");
    e.feed("3ix<Esc>u");
    assert_eq!(text(&e), "a");
}

#[test]
fn undo_puts_the_cursor_at_the_change() {
    let mut e = ed("a\nb\nc\nd");
    e.feed("jjddggu");
    assert_eq!(cur(&e), (2, 0));
}

#[test]
fn dot_repeat() {
    assert_eq!(run("a b c d", "dw."), "c d");
    assert_eq!(run("a b c d", "dw2."), "d");
    assert_eq!(run("a b c d e", "2dw."), "e");
    assert_eq!(run("abcdef", "x..."), "ef");
    assert_eq!(run("one two three", "cwx<Esc>w.w."), "x x x");
    assert_eq!(run("a\nb\nc", "A!<Esc>j.j."), "a!\nb!\nc!");
    assert_eq!(run("a\nb", "ox<Esc>."), "a\nx\nx\nb");
    assert_eq!(run("a\nb\nc", "dd."), "c");
    assert_eq!(run("a\nb\nc", ">>j."), "    a\n    b\nc");
    assert_eq!(run("a b c", "ix<Esc>w.w."), "xa xb xc");
    assert_eq!(run("(a) (b)", "ci(x<Esc>$."), "(x) (x)");
    assert_eq!(run("a\nb\nc\nd", "yyp.."), "a\na\na\na\nb\nc\nd");
    assert_eq!(run("abc abc", "rxw."), "xbc xbc");
    assert_eq!(run("a\nb\nc\nd", "J."), "a b c\nd");
    // A failed command does not replace what `.` repeats.
    assert_eq!(run("a b c", "dwdfz."), "c");
    // Motions do not either.
    assert_eq!(run("a b c", "xww."), " b ");
}

// ----- visual modes ------------------------------------------------------

#[test]
fn charwise_visual() {
    assert_eq!(run("one two three", "ved"), " two three");
    assert_eq!(run("one two three", "wvey0P"), "twoone two three");
    assert_eq!(run("one two three", "wvbd"), "wo three");
    assert_eq!(run("one two three", "wviwd"), "one  three");
    assert_eq!(run("one two three", "vawd"), "two three");
    assert_eq!(run("one\ntwo", "vjd"), "wo");
    assert_eq!(run("one\ntwo", "v$d"), "two");
    assert_eq!(run("one two", "vecx<Esc>"), "x two");
    assert_eq!(run("one two", "veU"), "ONE two");
    assert_eq!(run("ONE two", "veu"), "one two");
    assert_eq!(run("one two", "ve~"), "ONE two");
    assert_eq!(run("one two", "verx"), "xxx two");
    assert_eq!(run("f(a, b)", "favi(d"), "f()");
    assert_eq!(run("one two", "wvod"), "one wo");
    assert_eq!(run("one two", "wvo0d"), "wo");
    assert_eq!(run("one two", "v<Esc>x"), "ne two");
}

#[test]
fn linewise_visual() {
    let t = "a\nb\nc\nd";
    assert_eq!(run(t, "Vd"), "b\nc\nd");
    assert_eq!(run(t, "Vjd"), "c\nd");
    assert_eq!(run(t, "jVjyGp"), "a\nb\nc\nd\nb\nc");
    assert_eq!(run(t, "Vj>"), "    a\n    b\nc\nd");
    assert_eq!(run(t, "Vj2>"), "        a\n        b\nc\nd");
    assert_eq!(run(t, "VjJ"), "a b\nc\nd");
    assert_eq!(run(t, "Vjcx<Esc>"), "x\nc\nd");
    assert_eq!(run(t, "VGd"), "");
    assert_eq!(run(t, "vjD"), "c\nd");
    assert_eq!(run("a\nb\n\nc", "vipd"), "\nc");
    assert_eq!(run(t, "yyjVjp"), "a\na\nd");
    assert_eq!(run("one two\nx", "yiwjVp"), "one two\none");
    // Insert and append on every selected line.
    assert_eq!(run(t, "VjI# <Esc>"), "# a\n# b\nc\nd");
    assert_eq!(run(t, "VjA;<Esc>"), "a;\nb;\nc\nd");
}

#[test]
fn switching_visual_modes_and_reselecting() {
    assert_eq!(run("ab\ncd", "vVd"), "cd");
    assert_eq!(run("ab\ncd", "Vvd"), "b\ncd");
    assert_eq!(run("ab\ncd\nef", "Vj<Esc>Ggvd"), "ef");
    let mut e = ed("ab");
    e.feed("vv");
    assert_eq!(e.mode, Mode::Normal);
}

#[test]
fn visual_dot_repeat() {
    assert_eq!(run("abcdef", "vld."), "ef");
    assert_eq!(run("a\nb\nc\nd\ne", "Vjdj."), "c");
    assert_eq!(run("one two", "veUw."), "ONE TWO");
}

// ----- visual block ------------------------------------------------------

const GRID: &str = "abcd\nefgh\nijkl";

#[test]
fn block_delete_and_yank() {
    assert_eq!(run(GRID, "l<C-v>jld"), "ad\neh\nijkl");
    assert_eq!(run(GRID, "<C-v>jjx"), "bcd\nfgh\njkl");
    assert_eq!(at(GRID, "l<C-v>jld"), (0, 1));
    assert_eq!(run(GRID, "l<C-v>jly$p"), "abcdbc\nefghfg\nijkl");
    assert_eq!(run(GRID, "<C-v>jyGo<Esc>p"), "abcd\nefgh\nijkl\na\ne");
    // Pasting a block pads short lines.
    assert_eq!(run("abc\n\nx", "l<C-v>ly$p"), "abcbc\n\nx");
    assert_eq!(run("ab\ncd\n\nx", "<C-v>jlyjj$p"), "ab\ncd\nab\ncdx");
}

#[test]
fn block_put_keeps_columns_aligned() {
    assert_eq!(run("a\nbb\nc..\nd..", "<C-v>jlyjjP"), "a\nbb\na c..\nbbd..");
}

#[test]
fn block_insert_and_append() {
    assert_eq!(run(GRID, "<C-v>jjI# <Esc>"), "# abcd\n# efgh\n# ijkl");
    assert_eq!(run(GRID, "l<C-v>jI-<Esc>"), "a-bcd\ne-fgh\nijkl");
    assert_eq!(run(GRID, "l<C-v>jlA-<Esc>"), "abc-d\nefg-h\nijkl");
    assert_eq!(at(GRID, "l<C-v>jI-<Esc>"), (0, 1));
    // Typing can include corrections; the result is what is repeated.
    assert_eq!(run(GRID, "<C-v>jIxy<BS>z<Esc>"), "xzabcd\nxzefgh\nijkl");
    // Short lines are skipped by I and padded by A.
    assert_eq!(run("abcd\ne\nijkl", "ll<C-v>jjI-<Esc>"), "ab-cd\ne\nij-kl");
    assert_eq!(run("abcd\ne\nijkl", "ll<C-v>jjA-<Esc>"), "abc-d\ne  -\nijk-l");
    // jk works as the escape here too.
    assert_eq!(run(GRID, "<C-v>jI#jk"), "#abcd\n#efgh\nijkl");
}

#[test]
fn block_with_ragged_right_edge() {
    let t = "a\nbbb\ncc";
    assert_eq!(run(t, "<C-v>jj$A;<Esc>"), "a;\nbbb;\ncc;");
    assert_eq!(run(t, "<C-v>jj$d"), "\n\n");
    assert_eq!(run("xa\nxbbb\nxcc", "l<C-v>jj$cQ<Esc>"), "xQ\nxQ\nxQ");
    assert_eq!(run("xa\nxbbb\nxcc", "l<C-v>jj$y$p"), "xaa\nxbbbbbb\nxccc c");
    assert_eq!(run("ab\nabcd\nabc", "l<C-v>jjD"), "a\na\na");
}

#[test]
fn block_change_and_replace() {
    assert_eq!(run(GRID, "l<C-v>jlcX<Esc>"), "aXd\neXh\nijkl");
    assert_eq!(run(GRID, "l<C-v>jjlr-"), "a--d\ne--h\ni--l");
    assert_eq!(run(GRID, "l<C-v>jlU"), "aBCd\neFGh\nijkl");
    assert_eq!(run(GRID, "<C-v>jlcXY<Esc>u"), GRID);
    // Lines too short to reach the block are left alone.
    assert_eq!(run("abcd\ne\nijkl", "ll<C-v>jjcX<Esc>"), "abXd\ne\nijXl");
}

#[test]
fn block_keeps_its_width_across_short_lines() {
    assert_eq!(run("abcd\ne\nijkl", "l<C-v>ljjd"), "ad\ne\nil");
}

#[test]
fn block_corner_swaps() {
    assert_eq!(run(GRID, "l<C-v>jlokd"), "ad\neh\nijkl");
    assert_eq!(run(GRID, "l<C-v>jlOhd"), "d\nh\nijkl");
}

#[test]
fn block_dot_repeat() {
    assert_eq!(run("abcd\nefgh\nijkl\nmnop", "<C-v>jI#<Esc>jj."), "#abcd\n#efgh\n#ijkl\n#mnop");
    assert_eq!(run("abcd\nefgh\nijkl\nmnop", "<C-v>jldjj."), "cd\ngh\nkl\nop");
    assert_eq!(run("abcd\nefgh\nijkl\nmnop", "l<C-v>jcX<Esc>jj."), "aXcd\neXgh\niXkl\nmXop");
    assert_eq!(run("a\nbbb\ncc\nd", "<C-v>j$A;<Esc>jj."), "a;\nbbb;\ncc;\nd;");
}

#[test]
fn block_with_tabs_uses_display_columns() {
    // The tab is four columns wide, so column 4 is `b` and `f`.
    assert_eq!(run("\tbc\nabcdfg", "l<C-v>jd"), "\tc\nabcdg");
}

// ----- search ------------------------------------------------------------

#[test]
fn search() {
    let t = "foo bar\nbaz foo\nFoo end";
    assert_eq!(at(t, "/foo<CR>"), (1, 4));
    assert_eq!(at(t, "/foo<CR>n"), (2, 0));
    assert_eq!(at(t, "/foo<CR>nn"), (0, 0));
    assert_eq!(at(t, "/foo<CR>N"), (0, 0));
    assert_eq!(at(t, "?foo<CR>"), (2, 0));
    assert_eq!(at(t, "?foo<CR>n"), (1, 4));
    assert_eq!(at(t, "/nothing<CR>"), (0, 0));
    assert_eq!(at(t, "/foo\\C<CR>n"), (0, 0));
    assert_eq!(at(t, "*"), (1, 4));
    assert_eq!(at(t, "#"), (2, 0));
    assert_eq!(at(t, "/ba.<CR>"), (0, 4));
    assert_eq!(at(t, "/ba.<CR>n"), (1, 0));
    assert_eq!(run(t, "/foo<CR>dn"), "foo bar\nbaz \nFoo end");
}

#[test]
fn search_uses_vim_pattern_syntax() {
    assert_eq!(at("x f(a) b", "/f(a)<CR>"), (0, 2));
    assert_eq!(at("x foo foobar", "/\\<foobar\\><CR>"), (0, 6));
    assert_eq!(at("x ab abab", "/\\(ab\\)\\+ <CR>"), (0, 2));
    assert_eq!(at("x a|b a", "/a|b<CR>"), (0, 2));
    assert_eq!(at("x cat dog", "/dog\\|cat<CR>"), (0, 2));
    assert_eq!(at("x aaa", "/a\\{3}<CR>"), (0, 2));
    assert_eq!(at("x [y", "/[y<CR>"), (0, 2));
}

#[test]
fn incremental_search_previews_and_cancels() {
    let mut e = ed("one\ntwo\nthree");
    e.feed("/thr");
    assert_eq!(cur(&e), (2, 0));
    e.feed("<Esc>");
    assert_eq!(cur(&e), (0, 0));
    assert_eq!(e.mode, Mode::Normal);
    e.feed("/two<CR>");
    assert!(e.search.hl);
    e.feed("<Space><Space>");
    assert!(!e.search.hl);
    e.feed("n");
    assert!(e.search.hl);
}

// ----- ex commands -------------------------------------------------------

#[test]
fn substitute() {
    assert_eq!(run("a a\na a", ":s/a/b/<CR>"), "b a\na a");
    assert_eq!(run("a a\na a", ":s/a/b/g<CR>"), "b b\na a");
    assert_eq!(run("a a\na a", ":%s/a/b/g<CR>"), "b b\nb b");
    assert_eq!(run("a\na\na", ":2,3s/a/b/<CR>"), "a\nb\nb");
    assert_eq!(run("a\na\na", ":2,$s/a/b<CR>"), "a\nb\nb");
    assert_eq!(run("a\na\na", "jVj:s/a/b/<CR>"), "a\nb\nb");
    assert_eq!(run("ab", ":s/\\(a\\)\\(b\\)/\\2\\1/<CR>"), "ba");
    assert_eq!(run("ab", ":s/a/[&]/<CR>"), "[a]b");
    assert_eq!(run("a/b", ":s/\\//-/<CR>"), "a-b");
    assert_eq!(run("a/b", ":s#/#-#<CR>"), "a-b");
    assert_eq!(run("a,b", ":s/,/\\r/<CR>"), "a\nb");
    assert_eq!(run("$x", ":s/x/$1/<CR>"), "$$1");
    assert_eq!(run("foo", "/o<CR>:s//0/g<CR>"), "f00");
    let mut e = ed("a\na");
    e.feed(":%s/a/b/<CR>u");
    assert_eq!(text(&e), "a\na");
}

#[test]
fn ex_line_commands() {
    assert_eq!(at("a\nb\nc", ":3<CR>"), (2, 0));
    assert_eq!(at("a\nb\nc", ":$<CR>"), (2, 0));
    assert_eq!(run("a\nb\nc", ":2d<CR>"), "a\nc");
    assert_eq!(run("a\nb\nc", ":2,3d<CR>"), "a");
    assert_eq!(run("a\nb\nc", ":.,+1d<CR>"), "c");
    let mut e = ed("a");
    e.feed(":bogus<CR>");
    assert!(e.msg.as_ref().is_some_and(|m| m.1));
    // Backspace on an empty command line closes it.
    e.feed(":<BS>");
    assert_eq!(e.mode, Mode::Normal);
}

#[test]
fn command_history() {
    let mut e = ed("a\nb\nc");
    e.feed(":3<CR>gg:<Up><CR>");
    assert_eq!(cur(&e), (2, 0));
}

#[test]
fn history_is_filtered_by_what_was_typed() {
    let mut e = ed("a\nb\nc");
    let typed = |e: &Editor| e.cmd.as_ref().unwrap().text.clone();
    e.feed(":s/a/x/<CR>:2<CR>:s/b/y/<CR>:3<CR>:noh<CR>");

    // Up only offers commands that start with what was typed.
    e.feed(":s<Up>");
    assert_eq!(typed(&e), "s/b/y/");
    e.feed("<Up>");
    assert_eq!(typed(&e), "s/a/x/");
    e.feed("<Up>");
    assert_eq!(typed(&e), "s/a/x/");
    e.feed("<Down><Down>");
    assert_eq!(typed(&e), "s");
    // Editing starts a new filter.
    e.feed("<Up><BS><BS><BS><BS><Up>");
    assert_eq!(typed(&e), "s/b/y/");
    e.feed("<Esc>");

    // With nothing typed everything is offered, newest first.
    e.feed(":<Up>");
    assert_eq!(typed(&e), "noh");
    e.feed("<Up><Up>");
    assert_eq!(typed(&e), "s/b/y/");
    e.feed("<Esc>");
    // Ctrl-p ignores what was typed.
    e.feed(":s<C-p>");
    assert_eq!(typed(&e), "noh");
    e.feed("<Esc>");
}

#[test]
fn replace_mode() {
    let mut e = ed("import os\nab");
    e.feed("wRfmt<Esc>");
    assert_eq!(text(&e), "import fmt\nab");
    assert_eq!(cur(&e), (0, 9));
    assert_eq!(e.mode, Mode::Normal);
    // Backspace puts back what was overwritten, and only that.
    e.feed("0Rxyz<BS><BS><BS><BS><Esc>");
    assert_eq!(text(&e), "import fmt\nab");
    e.feed("0Rxy<BS>");
    assert_eq!(text(&e), "xmport fmt\nab");
    e.feed("<Esc>u");
    assert_eq!(text(&e), "import fmt\nab");
    // Past the end of the line it appends.
    e.feed("jRwxyz<Esc>");
    assert_eq!(text(&e), "import fmt\nwxyz");
    // `.` and undo treat it as one change; `jk` leaves it too.
    e.feed("gg0RIMjk");
    assert_eq!(text(&e), "IMport fmt\nwxyz");
    e.feed("w.");
    assert_eq!(text(&e), "IMport IMt\nwxyz");
    e.feed("u");
    assert_eq!(text(&e), "IMport fmt\nwxyz");
    e.feed("R");
    assert!(render::render(&e).line(e.size.1 as usize - 1).contains("REPLACE"));
}

#[test]
fn substitute_with_confirm() {
    let src = "web-1 web-1\nweb-1\nother\nweb-1";
    let mut e = ed(src);
    e.feed(":%s/web-1/foobar-1/gc<CR>");
    assert_eq!(cur(&e), (0, 0));
    assert!(e.msg.as_ref().unwrap().0.starts_with("replace with foobar-1 (y/n/a/q/l)?"));
    e.feed("y");
    assert_eq!(cur(&e), (0, 9));
    e.feed("n");
    assert_eq!(cur(&e), (1, 0));
    e.feed("y");
    assert_eq!(cur(&e), (3, 0));
    e.feed("n");
    assert!(e.confirm.is_none());
    assert_eq!(text(&e), "foobar-1 web-1\nfoobar-1\nother\nweb-1");
    assert_eq!(e.msg.as_ref().unwrap().0, "2 substitutions");
    // The whole thing is one undo step.
    e.feed("u");
    assert_eq!(text(&e), src);

    // `a` does the rest, `q` and `l` stop early.
    e.feed(":%s/web-1/x/gc<CR>na");
    assert_eq!(text(&e), "web-1 x\nx\nother\nx");
    e.feed("u:%s/web-1/x/gc<CR>yq");
    assert_eq!(text(&e), "x web-1\nweb-1\nother\nweb-1");
    assert!(e.confirm.is_none());
    e.feed("u:%s/web-1/x/gc<CR>nl");
    assert_eq!(text(&e), "web-1 x\nweb-1\nother\nweb-1");
    // Keys go back to the editor afterwards.
    e.feed("ugg0x");
    assert_eq!(text(&e), "eb-1 web-1\nweb-1\nother\nweb-1");

    // Without `g` only the first match on each line is offered.
    let mut e = ed("a a\na");
    e.feed(":%s/a/bb/c<CR>yy");
    assert_eq!(text(&e), "bb a\nbb");
    assert!(e.confirm.is_none());
    // Groups, and replacements that contain the pattern or add lines.
    let mut e = ed("k=v k=v\nk=v");
    e.feed(":%s/\\(k\\)=\\(v\\)/\\2=\\1 k=v/gc<CR>yyy");
    assert_eq!(text(&e), "v=k k=v v=k k=v\nv=k k=v");
    let mut e = ed("a,b,c\nd,e");
    e.feed(":1s/,/\\r/gc<CR>yy");
    assert_eq!(text(&e), "a\nb\nc\nd,e");
    assert!(e.confirm.is_none());
    e.feed(":s/zzz/y/c<CR>");
    assert!(e.msg.as_ref().unwrap().1);
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("vx-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn files_write_quit_and_buffers() {
    let dir = temp_dir("files");
    let a = dir.join("a.txt");
    let b = dir.join("b.txt");
    std::fs::write(&a, "alpha\n").unwrap();
    std::fs::write(&b, "beta").unwrap();

    let mut e = Editor::new();
    e.open(&a);
    assert_eq!(e.bufs.len(), 1);
    assert_eq!(text(&e), "alpha");

    // Quitting with unsaved changes is refused.
    e.feed("x:q<CR>");
    assert!(!e.quit);
    assert!(e.buf().modified());
    e.feed(":w<CR>");
    assert!(!e.buf().modified());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "lpha\n");

    // A second file becomes a second buffer; the first stays loaded.
    e.feed(&format!(":e {}<CR>", b.display()));
    assert_eq!(e.bufs.len(), 2);
    assert_eq!(text(&e), "beta");
    e.feed("x<Space>n");
    assert_eq!(text(&e), "lpha");
    e.feed("<Space>p");
    assert_eq!(text(&e), "eta");
    e.feed(":b 1<CR>");
    assert_eq!(text(&e), "lpha");
    // The hidden buffer is still modified, so :q refuses, :wqa does not.
    e.feed(":q<CR>");
    assert!(!e.quit);
    e.feed(":wqa<CR>");
    assert!(e.quit);
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "eta\n");

    // Write to a new name, and :q! discards changes.
    let mut e = Editor::new();
    let c = dir.join("c.txt");
    e.feed(&format!("ihello<Esc>:w {}<CR>", c.display()));
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "hello\n");
    assert!(!e.buf().modified());
    e.feed("x:q!<CR>");
    assert!(e.quit);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn open_files_are_restored_for_a_bare_start() {
    let dir = tree_dir("session");
    let state = dir.join("state/positions");
    let session = dir.join("state/sessions/here");
    let start = |session: Option<&std::path::Path>| {
        let mut e = Editor::new();
        e.load_state(Some(state.clone()));
        e.handle(Event::Resize(80, 24));
        if let Some(s) = session {
            e.load_session(s.to_path_buf());
        }
        e
    };
    let open: fn(&Editor) -> Vec<String> = |e| e.bufs.iter().map(|b| b.name()).collect();

    // Nothing saved yet: an empty editor, which saves on the way out.
    let mut e = start(Some(&session));
    assert!(e.bufs[0].path.is_none() && e.msg.is_none());
    e.open(&dir.join("Cargo.toml"));
    e.open(&dir.join("src/main.rs"));
    e.open(&dir.join("readme.md"));
    e.open_tree(dir.clone());
    e.feed("><Space>c:b src/main.rs<CR>ll:q<CR>");
    assert!(e.quit);

    // Same files in the same order, same current file, cursor and tree.
    let mut e = start(Some(&session));
    assert_eq!(open(&e).len(), 3);
    assert!(open(&e)[0].ends_with("Cargo.toml") && open(&e)[2].ends_with("readme.md"));
    assert!(e.buf().name().ends_with("main.rs"));
    assert_eq!(cur(&e), (0, 2));
    assert!(e.tree.as_ref().is_some_and(|t| t.root == dir) && !e.tree_focus);
    assert_eq!(e.tree_rect.w, 35);
    assert_eq!(e.msg.as_ref().unwrap().0, "Reopened 3 files from last time");

    // Started on a named file, vx neither restores nor overwrites it.
    e.feed(":q<CR>");
    let mut one = start(None);
    one.open(&dir.join("readme.md"));
    assert_eq!(open(&one).len(), 1);
    one.feed(":q<CR>");
    assert!(one.quit);

    // Files deleted in the meantime are skipped.
    std::fs::remove_file(dir.join("readme.md")).unwrap();
    let mut e = start(Some(&session));
    assert_eq!(open(&e).len(), 2);
    assert!(e.buf().name().ends_with("main.rs"));
    // Closing everything leaves nothing to restore.
    e.feed(":bd<CR>:bd<CR><Space>t:q<CR>");
    assert!(e.quit);
    let e = start(Some(&session));
    assert!(e.bufs.len() == 1 && e.bufs[0].path.is_none() && e.tree.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Rewrite a file the way another program would, making sure its
/// timestamp moves even on a coarse clock.
fn rewrite(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(later).unwrap();
}

#[test]
fn files_changed_on_disk_are_noticed_on_focus() {
    let dir = temp_dir("changed");
    let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
    std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
    std::fs::write(&b, "bee\n").unwrap();
    let mut e = Editor::new();
    e.handle(Event::Resize(100, 24));
    e.open(&b);
    e.open(&a);
    let msg = |e: &Editor| e.msg.clone().map(|m| m.0).unwrap_or_default();

    // Nothing changed, or only the timestamp: no question.
    e.handle(Event::Focus);
    assert!(e.changed.is_empty());
    rewrite(&a, "one\ntwo\nthree\n");
    e.feed("j");
    e.handle(Event::Focus);
    assert!(e.changed.is_empty() && e.msg.is_none());

    // Changed under an untouched buffer: asked, and `l` loads it.
    rewrite(&a, "one\nTWO\nthree\nfour\n");
    e.handle(Event::Focus);
    assert_eq!(msg(&e), "\"a.txt\" changed on disk: (l)oad it or (k)eep this?");
    assert_eq!(text(&e), "one\ntwo\nthree");
    // Other keys do not get through, and the question stays.
    e.feed("ddx");
    assert_eq!(text(&e), "one\ntwo\nthree");
    assert!(msg(&e).contains("changed on disk"));
    e.feed("l");
    assert_eq!(text(&e), "one\nTWO\nthree\nfour");
    assert!(!e.buf().modified() && e.changed.is_empty());
    assert_eq!(cur(&e), (1, 0));
    assert!(msg(&e).contains("loaded from disk"));
    // The load is one undo step, and asking does not repeat.
    e.feed("u");
    assert_eq!(text(&e), "one\ntwo\nthree");
    e.feed("<C-r>");
    e.handle(Event::Focus);
    assert!(e.changed.is_empty());

    // Changed under unsaved edits: the question says so; `k` keeps them.
    e.feed("ggxxx");
    rewrite(&a, "theirs\n");
    e.handle(Event::Focus);
    assert_eq!(msg(&e), "\"a.txt\" changed on disk and has unsaved edits: (l)oad it or (k)eep this?");
    e.feed("k");
    assert_eq!(text(&e), "\nTWO\nthree\nfour");
    assert!(e.buf().modified() && e.changed.is_empty());
    // Having answered, the same change is not asked about again.
    e.handle(Event::Focus);
    assert!(e.changed.is_empty());
    e.feed(":w<CR>");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "\nTWO\nthree\nfour\n");
    e.handle(Event::Focus);
    assert!(e.changed.is_empty());

    // The question waits for normal mode, and covers hidden buffers.
    rewrite(&b, "bumble\n");
    e.feed("ihello");
    e.handle(Event::Focus);
    e.feed(" l");
    assert_eq!(e.mode, Mode::Insert);
    e.feed("<Esc>");
    assert!(msg(&e).starts_with("\"b.txt\" changed on disk:"));
    e.feed("l:b b.txt<CR>");
    assert_eq!(text(&e), "bumble");

    // A deleted file is reported; the buffer stays.
    std::fs::remove_file(&b).unwrap();
    e.handle(Event::Focus);
    assert!(msg(&e).contains("no longer exists"));
    assert_eq!(text(&e), "bumble");
    e.handle(Event::Focus);
    assert!(e.changed.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn cursor_position_is_restored_when_reopening() {
    let dir = temp_dir("state");
    let file = dir.join("f.txt");
    std::fs::write(&file, "a\nb\nc\nd\n").unwrap();
    let state = dir.join("state/positions");

    let mut e = Editor::new();
    e.load_state(Some(state.clone()));
    e.open(&file);
    e.feed("jj:q<CR>");
    assert!(e.quit);

    let mut e = Editor::new();
    e.load_state(Some(state));
    e.open(&file);
    assert_eq!(cur(&e), (2, 0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn makefiles_get_real_tabs() {
    let dir = temp_dir("tabs");
    let mut e = Editor::new();
    e.open(&dir.join("Makefile"));
    e.feed("iall:<CR><Tab>echo<Esc>");
    assert_eq!(text(&e), "all:\n\techo");
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- view --------------------------------------------------------------

fn numbered(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn view_follows_the_cursor() {
    // 24 rows: one for the buffer bar, one for the status line, 22 of text.
    let mut e = ed(&numbered(100));
    e.feed("G");
    assert_eq!(e.win().top, 78);
    e.feed("gg");
    assert_eq!(e.win().top, 0);
    e.feed("30Gzt");
    assert_eq!(e.win().top, 29);
    e.feed("zb");
    assert_eq!(e.win().top, 8);
    e.feed("zz");
    assert_eq!(e.win().top, 18);
    e.feed("gg<C-d>");
    assert_eq!((e.win().top, e.cur().line), (11, 11));
    e.feed("<C-u>");
    assert_eq!((e.win().top, e.cur().line), (0, 0));
    e.feed("<C-f>");
    assert_eq!((e.win().top, e.cur().line), (20, 20));
    e.feed("<C-e>");
    assert_eq!((e.win().top, e.cur().line), (21, 21));
    e.feed("L");
    assert_eq!(e.cur().line, 42);
    e.feed("H");
    assert_eq!(e.cur().line, 21);
    e.feed("M");
    assert_eq!(e.cur().line, 31);
}

#[test]
fn long_lines_wrap() {
    let long = "x".repeat(200);
    let mut e = ed(&format!("{long}\nshort"));
    let f = render::render(&e);
    // 80 columns minus a 4-column gutter leaves 76 per row.
    assert_eq!(f.line(1), format!("  1 {}", "x".repeat(76)));
    assert_eq!(f.line(3), format!("    {}", "x".repeat(48)));
    assert_eq!(f.line(4), "  2 short");
    e.feed("$");
    let f = render::render(&e);
    assert_eq!(f.cursor, Some((4 + 47, 3)));
}

#[test]
fn screen_layout() {
    let mut e = ed("fn main() {\n}");
    let f = render::render(&e);
    assert!(f.line(0).starts_with(" [No Name] │"));
    assert_eq!(f.line(1), "  1 fn main() {");
    assert_eq!(f.line(2), "  2 }");
    assert_eq!(f.line(3), "~");
    assert!(f.line(23).starts_with(" NORMAL  [No Name]  1:1"));
    assert_eq!(f.cursor, Some((4, 1)));

    e.feed("x");
    let f = render::render(&e);
    assert!(f.line(0).starts_with(" [No Name]+ │"));

    e.feed("i");
    assert!(render::render(&e).line(23).starts_with(" INSERT "));
    e.feed("<Esc><C-v>");
    assert!(render::render(&e).line(23).starts_with(" V-BLOCK "));
    e.feed("<Esc>:s/a/b");
    let f = render::render(&e);
    assert_eq!(f.line(23), ":s/a/b");
    assert_eq!(f.cursor, Some((6, 23)));
}

#[test]
fn column_80_is_marked() {
    let mut e = ed("short");
    e.handle(crate::editor::Event::Resize(100, 24));
    let f = render::render(&e);
    // Gutter is 4 wide, so buffer column 80 is screen column 83.
    assert_eq!(f.row(1)[83].style.bg, Some(4));
    assert_eq!(f.row(1)[82].style.bg, None);
}

#[test]
fn selection_and_search_are_highlighted() {
    let mut e = ed("one two one");
    e.feed("/one<CR>");
    let f = render::render(&e);
    assert_eq!(f.row(1)[4].style.bg, Some(222));
    assert_eq!(f.row(1)[12].style.bg, Some(222));
    assert_eq!(f.row(1)[8].style.bg, None);
    e.feed("<Space><Space>0ve");
    let f = render::render(&e);
    assert_eq!(f.row(1)[4].style.bg, Some(250));
    assert_eq!(f.row(1)[6].style.bg, Some(250));
    assert_eq!(f.row(1)[7].style.bg, None);
}

#[test]
fn resize_keeps_the_cursor_visible() {
    let mut e = ed(&numbered(100));
    e.feed("50G");
    e.handle(crate::editor::Event::Resize(40, 10));
    let w = e.win();
    assert!(w.top <= 49 && 49 < w.top + 8);
    assert_eq!(render::render(&e).h, 10);
}

#[test]
fn paste_event_inserts_text_verbatim() {
    let mut e = ed("");
    e.feed("i");
    e.handle(crate::editor::Event::Paste("fn f() {\r\n    x\r\n}".into()));
    e.feed("<Esc>");
    assert_eq!(text(&e), "fn f() {\n    x\n}");
    assert_eq!(e.cur(), Pos::new(2, 0));
}

#[test]
fn unicode_text() {
    assert_eq!(run("héllo wörld", "wdw"), "héllo ");
    assert_eq!(run("日本語 text", "x"), "本語 text");
    assert_eq!(run("日本語 text", "wD"), "日本語 ");
    // Wide chars take two display columns in a block.
    assert_eq!(run("日本\nabcd", "<C-v>jd"), "本\ncd");
}

// ----- splits ------------------------------------------------------------

#[test]
fn splits_share_the_buffer() {
    let mut e = ed("one\ntwo\nthree");
    e.feed("<Space>v");
    assert_eq!(e.wins.len(), 2);
    assert_eq!(e.focus, 1);
    // 80 columns: 39 and 40 with a separator between, each with a name bar.
    assert_eq!((e.wins[0].rect.x, e.wins[0].rect.w), (0, 39));
    assert_eq!((e.wins[1].rect.x, e.wins[1].rect.w), (40, 40));
    assert_eq!(e.wins[0].rect.h, 21);
    assert_eq!(e.wins[0].label, Some(22));

    // An edit in one window shows in the other, and cursors are separate.
    e.feed("Gdd");
    let f = render::render(&e);
    assert!(f.line(1).starts_with("  1 one"));
    assert!(f.line(1).contains("│  1 one"));
    assert!(f.line(3).starts_with("~"));
    assert_eq!(e.cur().line, 1);
    assert_eq!(e.wins[0].cur.pos.line, 0);
    assert!(f.line(22).starts_with(" [No Name]+"));

    // <leader>c moves between them.
    e.feed("<Space>c");
    assert_eq!(e.focus, 0);
    e.feed("<Space>c");
    assert_eq!(e.focus, 1);

    // :q closes the split, not the editor, and the buffer stays.
    e.feed(":q<CR>");
    assert!(!e.quit);
    assert_eq!(e.wins.len(), 1);
    assert_eq!(e.wins[0].label, None);
    assert_eq!(e.wins[0].rect.w, 80);
    assert_eq!(text(&e), "one\ntwo");
}

#[test]
fn stacked_and_nested_splits() {
    let mut e = ed("a");
    e.feed("<Space>s");
    assert_eq!((e.wins[0].rect.y, e.wins[0].rect.h), (1, 10));
    assert_eq!((e.wins[1].rect.y, e.wins[1].rect.h), (12, 10));
    e.feed("<Space>v");
    assert_eq!(e.wins.len(), 3);
    assert_eq!(e.focus, 2);
    assert_eq!((e.wins[2].rect.x, e.wins[2].rect.y), (40, 12));

    // Directional moves follow the screen.
    e.feed("<C-w>h");
    assert_eq!(e.focus, 1);
    e.feed("<C-w>k");
    assert_eq!(e.focus, 0);
    e.feed("<C-w>j<C-w>l");
    assert_eq!(e.focus, 2);
    e.feed("<C-w>w");
    assert_eq!(e.focus, 0);

    // Closing the top window gives its space back.
    e.feed("<C-w>c");
    assert_eq!(e.wins.len(), 2);
    assert_eq!(e.wins[0].rect.h + 1, 22);
    e.feed(":only<CR>");
    assert_eq!(e.wins.len(), 1);
    e.feed(":q<CR>");
    assert!(e.quit);
}

#[test]
fn windows_can_show_different_buffers() {
    let dir = temp_dir("splits");
    std::fs::write(dir.join("a.txt"), "alpha\n").unwrap();
    std::fs::write(dir.join("b.txt"), "beta\n").unwrap();
    let mut e = Editor::new();
    e.open(&dir.join("a.txt"));
    e.feed(&format!(":vsp {}<CR>", dir.join("b.txt").display()));
    assert_eq!(e.wins.len(), 2);
    assert_eq!(text(&e), "beta");
    e.feed("<Space>c");
    assert_eq!(text(&e), "alpha");

    // Buffer keys act on the focused split only.
    e.feed("<Space>2");
    assert_eq!(text(&e), "beta");
    e.feed("<Space>1");
    assert_eq!((e.wins[0].buf, e.wins[1].buf), (0, 1));

    // Closing a buffer moves every window off it.
    e.feed("<Space>c<Space>x");
    assert_eq!(e.bufs.len(), 1);
    assert_eq!((e.wins[0].buf, e.wins[1].buf), (0, 0));
    // A modified buffer is not closed.
    e.feed("x<Space>x");
    assert_eq!(e.bufs[0].path, Some(dir.join("a.txt")));
    assert!(e.msg.as_ref().is_some_and(|m| m.1));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- file tree ---------------------------------------------------------

fn tree_dir(name: &str) -> std::path::PathBuf {
    let dir = temp_dir(name);
    std::fs::create_dir_all(dir.join("src/deep")).unwrap();
    std::fs::create_dir_all(dir.join("node_modules")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("src/deep/x.rs"), "x\n").unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
    std::fs::write(dir.join("readme.md"), "hi\n").unwrap();
    std::fs::write(dir.join(".hidden"), "").unwrap();
    dir
}

fn names(e: &Editor) -> Vec<String> {
    e.tree.as_ref().unwrap().items.iter().filter(|i| !i.up).map(|i| format!("{}{}", "  ".repeat(i.depth), i.name)).collect()
}

#[test]
fn tree_lists_and_opens_files() {
    let dir = tree_dir("tree");
    let mut e = Editor::new();
    e.open_tree(dir.clone());
    assert!(e.tree_focus);
    // Directories first; dotfiles and node_modules are left out.
    assert_eq!(names(&e), ["src", "Cargo.toml", "readme.md"]);
    // The windows make room for the tree and its separator.
    assert_eq!((e.wins[0].rect.x, e.wins[0].rect.w), (31, 49));

    e.feed("<CR>");
    assert_eq!(names(&e), ["src", "  deep", "  main.rs", "Cargo.toml", "readme.md"]);
    e.feed("jj<CR>");
    assert!(!e.tree_focus);
    assert_eq!(text(&e), "fn main() {}");
    assert!(e.tree.is_some());

    let f = render::render(&e);
    assert!(f.line(1).starts_with("  .. (up a dir)"));
    assert!(f.line(2).starts_with("  ▾ src/"));
    assert!(f.line(4).starts_with("      main.rs"));
    assert!(f.line(1).contains("│  1 fn main() {}"));

    // <leader>c goes back to the tree; h collapses and walks up.
    e.feed("<Space>c");
    assert!(e.tree_focus);
    assert!(render::render(&e).line(23).starts_with(" TREE  src/main.rs"));
    e.feed("h");
    assert_eq!(e.tree.as_ref().unwrap().sel, 1);
    e.feed("h");
    assert_eq!(names(&e), ["src", "Cargo.toml", "readme.md"]);
    e.feed(".");
    assert_eq!(names(&e), ["src", ".hidden", "Cargo.toml", "readme.md"]);
    e.feed("Ggg");
    assert_eq!(e.tree.as_ref().unwrap().sel, 1);

    // <leader>t closes it from either side.
    e.feed("<Space>t");
    assert!(e.tree.is_none() && !e.tree_focus);
    assert_eq!(e.wins[0].rect.w, 80);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_goes_up_and_down_a_directory() {
    let dir = tree_dir("treeup");
    let mut e = Editor::new();
    e.open_tree(dir.join("src"));
    let t = |e: &Editor| {
        let t = e.tree.as_ref().unwrap();
        (t.root.clone(), t.selected().unwrap().path.clone())
    };
    // The tree opens on the first real entry, with `..` above it.
    assert_eq!(names(&e), ["deep", "main.rs"]);
    assert_eq!(t(&e), (dir.join("src"), dir.join("src/deep")));
    assert!(render::render(&e).line(1).starts_with("  .. (up a dir)"));

    // Enter on the row shows the parent, with where we came from open.
    e.feed("k<CR>");
    assert_eq!(names(&e), ["src", "  deep", "  main.rs", "Cargo.toml", "readme.md"]);
    assert_eq!(t(&e), (dir.clone(), dir.join("src")));
    // The row cannot be renamed or deleted, and new files go in the root.
    e.feed("kr");
    assert!(e.tree.as_ref().unwrap().prompt.is_none());
    e.feed("d");
    assert!(e.tree.as_ref().unwrap().prompt.is_none());
    e.feed("anew.txt<CR>");
    assert!(dir.join("new.txt").exists());

    // `C` makes a directory the root and `u` goes back up.
    e.feed("ggjC");
    assert_eq!(names(&e), ["x.rs"]);
    assert_eq!(t(&e), (dir.join("src/deep"), dir.join("src/deep/x.rs")));
    e.feed("u");
    assert_eq!(t(&e), (dir.join("src"), dir.join("src/deep")));
    // Files still open from the new root.
    e.feed("jj<CR>");
    assert_eq!(text(&e), "fn main() {}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_resizes() {
    let dir = tree_dir("treesize");
    let mut e = Editor::new();
    e.open_tree(dir.clone());
    let widths = |e: &Editor| (e.tree_rect.w, e.wins[0].rect.x, e.wins[0].rect.w);
    assert_eq!(widths(&e), (30, 31, 49));
    e.feed(">");
    assert_eq!(widths(&e), (35, 36, 44));
    e.feed("<lt><lt><lt>");
    assert_eq!(widths(&e), (20, 21, 59));
    // It stops at 10 columns, and leaves the text 20.
    e.feed("<lt><lt><lt><lt>");
    assert_eq!(widths(&e), (10, 11, 69));
    e.feed(">>>>>>>>>>>>>>>");
    assert_eq!(widths(&e), (60, 61, 19));
    e.feed("<lt>");
    assert_eq!(widths(&e), (55, 56, 24));
    // The width survives closing the tree, and a smaller screen.
    e.feed("<Space>t<Space>t");
    assert_eq!(e.tree_rect.w, 55);
    e.handle(Event::Resize(40, 24));
    assert_eq!(e.tree_rect.w, 20);
    e.feed("<lt>");
    assert_eq!(e.tree_rect.w, 15);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_reveals_the_current_file() {
    let dir = tree_dir("reveal");
    let mut e = Editor::new();
    e.open(&dir.join("src/deep/x.rs"));
    e.open_tree(dir.clone());
    assert_eq!(names(&e), ["src", "  deep", "    x.rs", "  main.rs", "Cargo.toml", "readme.md"]);
    assert_eq!(e.tree.as_ref().unwrap().sel, 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_search() {
    let dir = tree_dir("treesearch");
    let mut e = Editor::new();
    e.open_tree(dir.clone());
    e.feed("/read");
    assert_eq!(e.tree.as_ref().unwrap().sel, 3);
    e.feed("<Esc>");
    assert_eq!(e.tree.as_ref().unwrap().sel, 1);
    e.feed("/r<CR>");
    assert_eq!(e.tree.as_ref().unwrap().sel, 1);
    e.feed("n");
    assert_eq!(e.tree.as_ref().unwrap().sel, 2);
    e.feed("nN");
    assert_eq!(e.tree.as_ref().unwrap().sel, 2);
    // The `..` row is not a search hit.
    e.feed("/up a dir<CR>");
    assert_eq!(e.tree.as_ref().unwrap().sel, 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_creates_renames_and_deletes() {
    let dir = tree_dir("treeops");
    let mut e = Editor::new();
    e.open(&dir.join("readme.md"));
    e.open_tree(dir.clone());

    // Create a file inside the selected directory, and a directory.
    e.feed("gganew.rs<CR>");
    assert!(dir.join("src/new.rs").is_file());
    assert_eq!(e.tree.as_ref().unwrap().selected().unwrap().name, "new.rs");
    e.feed("Gadocs/<CR>");
    assert!(dir.join("docs").is_dir());
    e.feed("Gasrc<CR>");
    assert!(e.msg.as_ref().is_some_and(|m| m.1));

    // Rename; the open buffer follows.
    e.feed("Gr<C-u>notes/README.md<CR>");
    assert!(dir.join("notes/README.md").is_file());
    assert!(!dir.join("readme.md").exists());
    assert_eq!(e.bufs[0].path, Some(dir.join("notes/README.md")));
    assert_eq!(e.tree.as_ref().unwrap().selected().unwrap().name, "README.md");

    // Delete needs a yes; a directory with contents needs the whole word.
    e.feed("dn<CR>");
    assert!(dir.join("notes/README.md").exists());
    e.feed("dy<CR>");
    assert!(!dir.join("notes/README.md").exists());
    e.feed("/src<CR>dy<CR>");
    assert!(dir.join("src").exists());
    e.feed("dyes<CR>");
    assert!(!dir.join("src").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tree_shows_git_status() {
    let dir = tree_dir("treegit");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !git(&["init", "-q"]) {
        return; // No git here; nothing to check.
    }
    std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
    std::fs::create_dir_all(dir.join("target")).unwrap();
    std::fs::write(dir.join("target/out"), "").unwrap();
    assert!(git(&["add", "Cargo.toml", "src", ".gitignore"]));
    assert!(git(&["commit", "-q", "-m", "init"]));
    std::fs::write(dir.join("src/main.rs"), "changed\n").unwrap();

    let mut e = Editor::new();
    e.open_tree(dir.clone());
    let t = e.tree.as_ref().unwrap();
    let root = std::fs::canonicalize(&dir).unwrap();
    // Statuses are keyed by git's own idea of the path.
    if root == dir {
        assert_eq!(t.status(&dir.join("src/main.rs")), Some('M'));
        assert_eq!(t.status(&dir.join("src")), Some('•'));
        assert_eq!(t.status(&dir.join("readme.md")), Some('?'));
        assert_eq!(t.status(&dir.join("target/out")), Some('!'));
        assert_eq!(t.status(&dir.join("Cargo.toml")), None);
        assert!(render::render(&e).line(2).starts_with("• ▸ src/"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- fuzzy finder ------------------------------------------------------

use crate::picker::{PickKind, Picker, fuzzy};

fn score(query: &str, cand: &str) -> Option<i32> {
    let (q, c): (Vec<char>, Vec<char>) = (query.chars().collect(), cand.chars().collect());
    fuzzy(&q, &c, true).map(|r| r.0)
}

fn positions(query: &str, cand: &str) -> Vec<usize> {
    let (q, c): (Vec<char>, Vec<char>) = (query.chars().collect(), cand.chars().collect());
    fuzzy(&q, &c, true).unwrap().1
}

#[test]
fn fuzzy_matching() {
    assert!(score("mrs", "src/main.rs").is_some());
    assert!(score("srm", "src/main.rs").is_some());
    assert!(score("xyz", "src/main.rs").is_none());
    assert!(score("mainn", "main").is_none());
    assert_eq!(score("", "anything"), Some(0));
    // Characters must come in order.
    assert!(score("niam", "main").is_none());

    // A run beats scattered letters, and a word start beats mid-word.
    assert!(score("main", "src/main.rs") > score("main", "src/mxaxixn.rs"));
    assert!(score("buf", "src/buffer.rs") > score("buf", "src/rebuff.rs"));
    assert!(score("fb", "foo_bar.rs") > score("fb", "afxb.rs"));
    assert!(score("fb", "FooBar.rs") > score("fb", "afxb.rs"));

    assert_eq!(positions("main", "src/main.rs"), [4, 5, 6, 7]);
    assert_eq!(positions("smr", "src/main.rs"), [0, 4, 9]);
    assert_eq!(positions("ab", "xaxab"), [3, 4]);
}

#[test]
fn picker_ranks_and_filters() {
    let items = ["Cargo.toml", "src/buffer.rs", "src/main.rs", "src/render.rs", "docs/main-ideas.md"];
    let mut p = Picker::new(PickKind::Files, Default::default(), items.iter().map(|s| s.to_string()).collect());
    // No query: everything, in order.
    assert_eq!(p.matches.len(), 5);
    assert_eq!(p.selected(), Some("Cargo.toml"));

    p.query = "main".into();
    p.filter();
    assert_eq!(p.matches.len(), 2);
    assert_eq!(p.selected(), Some("src/main.rs"));

    // Terms separated by a space must all match.
    p.query = "main md".into();
    p.filter();
    assert_eq!(p.matches.len(), 1);
    assert_eq!(p.selected(), Some("docs/main-ideas.md"));

    // Lowercase ignores case; an uppercase letter does not.
    p.query = "cargo".into();
    p.filter();
    assert_eq!(p.selected(), Some("Cargo.toml"));
    p.query = "Main".into();
    p.filter();
    assert_eq!(p.matches.len(), 0);

    p.query = "rs".into();
    p.filter();
    assert_eq!(p.matches.len(), 3);
}

#[test]
fn file_picker_opens_files_and_skips_ignored_ones() {
    let dir = tree_dir("picker");
    std::fs::write(dir.join(".gitignore"), "build/\n*.log\n").unwrap();
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::write(dir.join("build/out.rs"), "").unwrap();
    std::fs::write(dir.join("debug.log"), "").unwrap();
    std::fs::write(dir.join(".git/config"), "").unwrap();

    let mut e = Editor::new();
    e.open_picker_in(PickKind::Files, dir.clone());
    let p = e.picker.as_ref().unwrap();
    // Dotfiles are listed; ignored files and .git are not. (tree_dir also
    // makes an empty node_modules, which has no files to list.)
    assert_eq!(p.items, [".gitignore", ".hidden", "Cargo.toml", "readme.md", "src/deep/x.rs", "src/main.rs"]);

    e.feed("main");
    let f = render::render(&e);
    assert!(f.line(2).contains("Files 1/6"));
    assert!(f.line(3).contains("> main"));
    assert!(f.line(5).contains("> src/main.rs"));
    e.feed("<CR>");
    assert!(e.picker.is_none());
    assert_eq!(text(&e), "fn main() {}");

    // Ctrl-n and Ctrl-p move; Ctrl-v opens in a split.
    e.open_picker_in(PickKind::Files, dir.clone());
    e.feed("rs<C-n>");
    assert_eq!(e.picker.as_ref().unwrap().sel, 1);
    e.feed("<C-p><C-p>");
    assert_eq!(e.picker.as_ref().unwrap().sel, 1);
    e.feed("<C-u>x.rs<C-v>");
    assert_eq!(e.wins.len(), 2);
    assert_eq!(text(&e), "x");

    // Esc closes without doing anything; keys do not reach the buffer.
    e.open_picker_in(PickKind::Files, dir.clone());
    e.feed("dd<Esc>");
    assert!(e.picker.is_none());
    assert_eq!(text(&e), "x");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn buffer_picker_switches_buffers() {
    let dir = tree_dir("bufpicker");
    let mut e = Editor::new();
    e.open(&dir.join("Cargo.toml"));
    e.open(&dir.join("readme.md"));
    e.open(&dir.join("src/main.rs"));
    e.open_picker_in(PickKind::Buffers, dir.clone());
    let p = e.picker.as_ref().unwrap();
    assert_eq!(p.items.len(), 3);
    // It starts on the current buffer.
    assert_eq!(p.sel, 2);
    e.feed("read<CR>");
    assert_eq!(text(&e), "hi");
    assert_eq!(e.bufs.len(), 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn leader_keys_open_the_pickers() {
    let mut e = ed("a");
    e.feed("<Space>b");
    assert_eq!(e.picker.as_ref().map(|p| p.kind), Some(PickKind::Buffers));
    e.feed("<Esc><Space>f");
    assert_eq!(e.picker.as_ref().map(|p| p.kind), Some(PickKind::Files));
}

// ----- background events and the jump list -------------------------------

use crate::editor::Event;
use crate::panel::Place;
use std::sync::mpsc::{Receiver, channel};

/// An editor that background work can report to, and the channel its
/// events come on.
fn shell_ed(text: &str) -> (Editor, Receiver<Event>) {
    let mut e = ed(text);
    let (tx, rx) = channel();
    e.events = Some(tx);
    (e, rx)
}

#[test]
fn shell_commands_have_moved_to_the_terminal() {
    let (mut e, _rx) = shell_ed("text");
    // `:!` says where to go instead of running anything.
    e.feed(":!echo hi<CR>");
    assert!(e.msg.as_ref().is_some_and(|m| m.1 && m.0.contains("<leader>o")));
    assert!(e.terminal.is_none());
    // `!` on its own is not a command any more.
    e.feed("!");
    assert_eq!((e.mode, e.pending.len()), (Mode::Normal, 0));
    assert_eq!(text(&e), "text");
    // <leader>o is the terminal.
    e.feed("<Space>o");
    assert!(e.term_open && e.terminal.is_some());
    e.feed("<C-\\>");
    assert!(!e.term_open && e.terminal.is_some());
}

#[test]
fn jump_list_walks_through_places() {
    let dir = temp_dir("jumps");
    let a = dir.join("a.txt");
    let b = dir.join("b.txt");
    std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
    std::fs::write(&b, "uno\ndos\n").unwrap();

    let mut e = ed("scratch");
    e.feed("<Space>j");
    assert!(e.msg.as_ref().is_some_and(|m| m.1));
    let place = |path: &std::path::Path, line, col, text: &str| Place { path: path.to_path_buf(), line, col, text: text.into() };
    e.places = vec![place(&a, 1, 1, "first"), place(&b, 1, 0, "second"), place(&a, 98, 0, "third")];
    e.place_at = None;

    e.feed("<Space>j");
    assert_eq!(e.buf().path, Some(a.clone()));
    assert_eq!(cur(&e), (1, 1));
    assert!(e.msg.as_ref().unwrap().0.starts_with("[1/3] "));
    assert!(e.msg.as_ref().unwrap().0.ends_with("first"));
    e.feed("<Space>j");
    assert_eq!(e.buf().path, Some(b.clone()));
    assert_eq!(cur(&e), (1, 0));
    // A line past the end of the file lands on the last line.
    e.feed("<Space>j");
    assert_eq!(e.buf().path, Some(a.clone()));
    assert_eq!(cur(&e), (2, 0));
    e.feed("<Space>j");
    assert!(e.msg.as_ref().is_some_and(|m| m.1));
    assert_eq!(e.place_at, Some(2));
    e.feed("<Space>k<Space>k");
    assert_eq!(cur(&e), (1, 1));
    assert_eq!(e.place_at, Some(0));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- project grep ------------------------------------------------------

/// Deliver search results until the grep popup has finished.
fn finish_grep(e: &mut Editor, rx: &Receiver<Event>) {
    while e.picker.as_ref().and_then(|p| p.grep.as_ref()).is_some_and(|g| g.searching) {
        let ev = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("grep did not finish");
        e.handle(ev);
    }
}

#[test]
fn grep_finds_lines_across_the_project() {
    let dir = tree_dir("grep");
    std::fs::write(dir.join("src/lib.rs"), "pub fn helper() {}\n\n    fn main_helper() {}\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::write(dir.join("build/gen.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("blob.bin"), b"fn main\0\0").unwrap();

    let (mut e, rx) = shell_ed("");
    e.open_picker_in(PickKind::Grep, dir.clone());
    // One letter is not searched.
    e.feed("m");
    assert!(!e.picker.as_ref().unwrap().grep.as_ref().unwrap().searching);
    e.feed("ain");
    finish_grep(&mut e, &rx);
    let p = e.picker.as_ref().unwrap();
    // Ignored and binary files are skipped; indentation is trimmed.
    assert_eq!(p.items, ["src/lib.rs:3: fn main_helper() {}", "src/main.rs:1: fn main() {}"]);
    assert_eq!(p.matches[0].positions, [17, 18, 19, 20]);
    let f = render::render(&e);
    assert!(f.line(2).contains("Grep 2"));
    assert!(f.line(5).contains("> src/lib.rs:3: fn main_helper() {}"));

    // Enter opens the hit and puts every hit on the jump list.
    e.feed("<CR>");
    assert!(e.picker.is_none());
    assert_eq!(e.buf().path, Some(dir.join("src/lib.rs")));
    assert_eq!(cur(&e), (2, 7));
    assert_eq!(e.places.len(), 2);
    e.feed("<Space>j");
    assert_eq!(e.buf().path, Some(dir.join("src/main.rs")));
    assert_eq!(cur(&e), (0, 3));
    assert!(e.msg.as_ref().unwrap().0.starts_with("[2/2] "));

    // Patterns use the same syntax as `/`; no match is not an error.
    e.open_picker_in(PickKind::Grep, dir.clone());
    e.feed("fn \\(helper\\|main\\)(");
    finish_grep(&mut e, &rx);
    assert_eq!(e.picker.as_ref().unwrap().items.len(), 2);
    e.feed("<C-u>zzzz");
    finish_grep(&mut e, &rx);
    assert_eq!(e.picker.as_ref().unwrap().items.len(), 0);
    e.feed("<CR><Esc>");
    assert!(e.picker.is_none());
    // :grep opens the popup with the pattern filled in.
    e.feed(":grep zzzz<CR>");
    assert_eq!(e.picker.as_ref().map(|p| (p.kind, p.query.as_str())), Some((PickKind::Grep, "zzzz")));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- git gutter --------------------------------------------------------

use crate::git::Hunk;

fn tracked(base: &str) -> Editor {
    let mut e = ed(base);
    e.bufs[0].set_base(Some(base.to_string()));
    e.feed("<Esc>");
    e
}

#[test]
fn hunks_track_edits() {
    let mut e = tracked("a\nb\nc\nd\ne");
    assert!(e.buf().hunks.is_empty());
    e.feed("jccB<Esc>");
    assert_eq!(e.buf().hunks, [Hunk { start: 1, added: 1, base_start: 1, removed: 1 }]);
    assert_eq!(e.buf().sign(1), Some('~'));
    assert_eq!(e.buf().sign(0), None);
    e.feed("Gonew<CR>lines<Esc>");
    assert_eq!(e.buf().hunks[1], Hunk { start: 5, added: 2, base_start: 5, removed: 0 });
    assert_eq!(e.buf().sign(6), Some('+'));
    e.feed("3Gdd");
    // A change and a removal next to each other are one hunk.
    assert_eq!(e.buf().hunks[0], Hunk { start: 1, added: 1, base_start: 1, removed: 2 });
    assert_eq!(e.buf().sign(1), Some('~'));
    // The mark for removed lines sits on the line above them.
    let mut e = tracked("a\nb\nc\nd\ne");
    e.feed("3Gdd");
    assert_eq!(e.buf().sign(1), Some('_'));
    e.feed("ggdd");
    assert_eq!(e.buf().sign(0), Some('‾'));

    let f = render::render(&e);
    assert_eq!(f.row(1)[3].ch, '‾');
    assert_eq!(f.row(1)[3].style.fg, Some(167));
    assert_eq!(f.line(1), "  1‾b");

    // Undoing everything clears the marks.
    e.feed("uu");
    assert_eq!(text(&e), "a\nb\nc\nd\ne");
    assert!(e.buf().hunks.is_empty());
    // An untracked buffer has none.
    let mut e = ed("a");
    e.feed("x");
    assert!(e.buf().hunks.is_empty());
}

#[test]
fn hunk_jumps_and_preview() {
    let mut e = tracked(&numbered(30));
    e.feed("5GccFIVE<Esc>20Gdd10Goten and a half<Esc>gg");
    assert_eq!(e.buf().hunks.len(), 3);
    e.feed("]c");
    assert_eq!(e.cur().line, 4);
    e.feed("]c");
    assert_eq!(e.cur().line, 10);
    e.feed("]c");
    assert_eq!(e.cur().line, 19);
    e.feed("]c");
    assert_eq!(e.cur().line, 19);
    e.feed("[c[c");
    assert_eq!(e.cur().line, 4);
    e.feed("2]c");
    assert_eq!(e.cur().line, 19);

    // Preview shows the diff for the change under the cursor.
    e.feed("gg<Space>h");
    assert!(e.panel.is_none());
    e.feed("5G<Space>h");
    let p = e.panel.as_ref().unwrap();
    assert_eq!(p.lines, ["@@ -5,1 +5,1 @@", "-line 5", "+FIVE"]);
    let f = render::render(&e);
    assert!(f.line(19).starts_with(" change 1/3 in [No Name]"));
    assert_eq!(f.line(21), " -line 5");
    assert_eq!(f.row(21)[1].style.fg, Some(167));
    assert_eq!(f.line(22), " +FIVE");
    // Any key closes it and is not passed on.
    e.feed("x");
    assert!(e.panel.is_none());
    assert_eq!(e.buf().line_string(4), "FIVE");
}

#[test]
fn gutter_compares_with_the_git_index() {
    let dir = temp_dir("gutter");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !git(&["init", "-q"]) {
        return; // No git here; nothing to check.
    }
    let file = dir.join("f.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.join("untracked.txt"), "x\n").unwrap();
    assert!(git(&["add", "f.txt"]));
    assert!(git(&["commit", "-q", "-m", "init"]));

    let (mut e, rx) = shell_ed("");
    e.open(&file);
    assert_eq!(e.buf().base.as_deref(), Some("one\ntwo\nthree\n"));
    e.feed("jccTWO<Esc>");
    assert_eq!(e.buf().sign(1), Some('~'));
    // Saving does not change the index, so the mark stays.
    e.feed(":w<CR>");
    assert_eq!(e.buf().sign(1), Some('~'));
    // Staging does; the marks follow when the terminal is put away.
    e.open_terminal(Some(("/bin/sh".into(), vec![])));
    term_type(&mut e, &format!("git -C {} add f.txt; echo staged-$((1+1))\n", dir.display()));
    term_until(&mut e, &rx, |t| has(t, "staged-2"));
    assert_eq!(e.buf().sign(1), Some('~'));
    e.feed("<C-\\>");
    assert_eq!(e.buf().sign(1), None);

    e.open(&dir.join("untracked.txt"));
    assert_eq!(e.buf().base, None);
    e.feed("x]c");
    assert!(e.msg.as_ref().is_some_and(|m| m.1));
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- syntax highlighting -----------------------------------------------

/// Foreground colour of each char on a screen row, from column `x`.
fn colours(e: &Editor, y: usize, x: usize, n: usize) -> Vec<Option<u8>> {
    render::render(e).row(y)[x..x + n].iter().map(|c| c.style.fg).collect()
}

#[test]
fn rust_is_highlighted() {
    let dir = temp_dir("syntax");
    let file = dir.join("a.rs");
    std::fs::write(&file, "// note\nfn main() {\n    let s = \"hi\";\n    foo(42);\n}\n").unwrap();
    let mut e = Editor::new();
    e.open(&file);
    e.feed("<Esc>");
    assert_eq!(e.buf().syntax.as_ref().map(|s| s.lang.name), Some("rust"));
    // Text starts at column 4, after the gutter.
    assert_eq!(colours(&e, 1, 4, 7), [Some(245); 7]); // comment
    assert_eq!(colours(&e, 2, 4, 2), [Some(173); 2]); // fn
    assert_eq!(colours(&e, 2, 7, 4), [Some(75); 4]); // main
    assert_eq!(colours(&e, 3, 8, 3), [Some(173); 3]); // let
    assert_eq!(colours(&e, 3, 16, 4), [Some(114); 4]); // "hi"
    assert_eq!(colours(&e, 4, 8, 3), [Some(75); 3]); // foo
    assert_eq!(colours(&e, 4, 12, 2), [Some(173); 2]); // 42

    // Edits are picked up: commenting a line out recolours it.
    e.feed("jjI// <Esc>");
    assert_eq!(colours(&e, 3, 8, 16), [Some(245); 16]);
    e.feed("u");
    assert_eq!(colours(&e, 3, 8, 3), [Some(173); 3]);

    // A selection is reverse video: the colour becomes the background.
    e.feed("ggjv");
    let f = render::render(&e);
    assert_eq!((f.row(2)[4].style.fg, f.row(2)[4].style.bg), (Some(235), Some(173)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn reparsing_after_edits_matches_a_fresh_parse() {
    let dir = temp_dir("reparse");
    let file = dir.join("a.rs");
    std::fs::write(&file, "fn a() {}\n\nfn b(x: u32) -> u32 {\n    x + 1\n}\n").unwrap();
    let mut e = Editor::new();
    e.open(&file);
    e.feed("<Esc>");
    // A mix of inserts, deletes, multi-byte text and an unclosed string.
    e.feed("ostruct S { name: String }<Esc>");
    e.feed("ggdd");
    e.feed("Golet s = \"héllo wörld<Esc>");
    e.feed("ggOfn c() { /* 日本語 */ }<Esc>");
    e.feed("jjcwenum<Esc>");
    e.feed("Gddu");
    e.feed(":w<CR>");
    let lines = e.buf().lines();
    let edited = e.buf().syntax.as_ref().unwrap().spans(0, lines - 1);

    let mut fresh = Editor::new();
    fresh.open(&file);
    fresh.feed("<Esc>");
    assert_eq!(text(&e), text(&fresh));
    assert_eq!(edited, fresh.buf().syntax.as_ref().unwrap().spans(0, lines - 1));
    assert!(edited.iter().any(|l| !l.is_empty()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_language_loads_and_colours_something() {
    let samples = [
        ("a.rs", "rust", "fn main() { let x = 1; }\n"),
        ("a.py", "python", "def f(x):\n    return \"s\"\n"),
        ("a.go", "go", "package main\nfunc main() { x := 1 }\n"),
        ("a.hs", "haskell", "module Main where\nmain :: IO ()\nmain = putStrLn \"hi\"\n"),
        ("a.c", "c", "int main(void) { return 0; }\n"),
        ("a.js", "javascript", "function f() { return \"s\"; }\n"),
        ("a.sh", "bash", "if [ -f x ]; then echo \"hi\"; fi\n"),
        ("a.json", "json", "{\"a\": [1, true, null]}\n"),
        ("Cargo.toml", "toml", "[package]\nname = \"x\"\n"),
        ("script", "python", "#!/usr/bin/env python3\nprint(\"hi\")\n"),
        ("run", "bash", "#!/bin/sh\necho hi\n"),
    ];
    let dir = temp_dir("langs");
    for (name, lang, src) in samples {
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        let mut e = Editor::new();
        e.open(&file);
        e.feed("<Esc>");
        let syntax = e.buf().syntax.as_ref().unwrap_or_else(|| panic!("no syntax for {name}"));
        assert_eq!(syntax.lang.name, lang, "{name}");
        let spans = syntax.spans(0, e.buf().last_line());
        assert!(spans.iter().any(|l| !l.is_empty()), "nothing coloured in {name}");
    }
    // Plain text and unnamed buffers are left alone.
    std::fs::write(dir.join("notes.txt"), "fn main() {}\n").unwrap();
    let mut e = Editor::new();
    e.open(&dir.join("notes.txt"));
    assert!(e.buf().syntax.is_none());
    // Saving under a name that has a language turns highlighting on.
    let mut e = ed("fn main() {}");
    e.feed(&format!(":w {}<CR>", dir.join("new.rs").display()));
    assert_eq!(e.buf().syntax.as_ref().map(|s| s.lang.name), Some("rust"));
    assert_eq!(colours(&e, 1, 4, 2), [Some(173); 2]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn multi_line_constructs_are_coloured_on_every_line() {
    let dir = temp_dir("multiline");
    let file = dir.join("a.rs");
    let body: String = (0..60).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&file, format!("/*\n{body}*/\nfn f() {{}}\n")).unwrap();
    let mut e = Editor::new();
    e.open(&file);
    // Scroll so the comment starts above the screen.
    e.feed("40Gzt");
    assert_eq!(colours(&e, 1, 4, 4), [Some(245); 4]);
    e.feed("G");
    assert_eq!(colours(&e, 22, 4, 2), [Some(173); 2]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "timing probe, run by hand"]
fn timing_probe() {
    let dir = temp_dir("timing");
    let file = dir.join("big.rs");
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/exec.rs")).unwrap();
    std::fs::write(&file, src.repeat(60)).unwrap();
    let mut e = Editor::new();
    let t = std::time::Instant::now();
    e.open(&file);
    e.feed("<Esc>");
    eprintln!("open {} lines: {:?}", e.buf().lines(), t.elapsed());
    e.feed("5000G");
    let t = std::time::Instant::now();
    for _ in 0..20 {
        e.feed("ix<Esc>");
    }
    eprintln!("per insert+escape: {:?}", t.elapsed() / 20);
    let t = std::time::Instant::now();
    for _ in 0..20 {
        let _ = render::render(&e);
    }
    eprintln!("per render: {:?}", t.elapsed() / 20);
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- language servers --------------------------------------------------

use crate::lsp::{frame, from_uri, read_messages, to_uri};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<Value>>>;

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Every whole-word use of `word`: (line, column in UTF-16 units).
fn uses(text: &str, word: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        for (i, _) in line.match_indices(word) {
            let before = line[..i].chars().next_back().is_some_and(word_char);
            let after = line[i + word.len()..].chars().next().is_some_and(word_char);
            if !before && !after {
                out.push((n, line[..i].encode_utf16().count()));
            }
        }
    }
    out
}

/// A stand-in language server. It knows the `.rs` files next to any file
/// it is shown, reports lines holding `BAD` or `WARN`, and treats
/// `fn name` as the definition of `name`.
fn fake_server(reader: std::io::PipeReader, writer: std::io::PipeWriter, log: Log) {
    use std::io::Write;
    let mut writer = Some(writer);
    let mut docs: std::collections::BTreeMap<String, String> = Default::default();
    read_messages(reader, |m| {
        log.lock().unwrap().push(m.clone());
        let mut send = |v: Value| {
            if let Some(w) = &mut writer {
                let _ = w.write_all(frame(&v).as_bytes()).and_then(|_| w.flush());
            }
        };
        let p = &m["params"];
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        // The word the request points at.
        let word = || -> String {
            let text = docs.get(&uri).cloned().unwrap_or_default();
            let line = text.lines().nth(p["position"]["line"].as_u64().unwrap() as usize).unwrap_or("").to_string();
            let units: Vec<u16> = line.encode_utf16().collect();
            let at = (p["position"]["character"].as_u64().unwrap() as usize).min(units.len());
            let col = String::from_utf16_lossy(&units[..at]).chars().count();
            let chars: Vec<char> = line.chars().collect();
            let start = (0..col).rev().take_while(|&i| word_char(chars[i])).last().unwrap_or(col);
            chars[start..].iter().take_while(|c| word_char(**c)).collect()
        };
        let range = |line: usize, col: usize, len: usize| {
            json!({"start": {"line": line, "character": col}, "end": {"line": line, "character": col + len}})
        };
        let result = match m["method"].as_str().unwrap_or("") {
            "initialize" => json!({"capabilities": {"completionProvider": {}}}),
            method @ ("textDocument/didOpen" | "textDocument/didChange") => {
                let text = if method.ends_with("didOpen") { &p["textDocument"]["text"] } else { &p["contentChanges"][0]["text"] };
                let text = text.as_str().unwrap().to_string();
                if text.contains("DIE") {
                    writer = None;
                    return;
                }
                let dir = from_uri(&uri).unwrap().parent().unwrap().to_path_buf();
                for entry in std::fs::read_dir(dir).unwrap().flatten() {
                    if entry.path().extension().is_some_and(|e| e == "rs") {
                        docs.entry(to_uri(&entry.path())).or_insert_with(|| std::fs::read_to_string(entry.path()).unwrap());
                    }
                }
                let mut diags = Vec::new();
                for (word, severity, message) in [("BAD", 1, "bad thing here\nmore detail"), ("WARN", 2, "careful now"), ("HINT", 4, "a hint")] {
                    for (line, col) in uses(&text, word) {
                        diags.push(json!({"range": range(line, col, word.len()), "severity": severity, "message": message}));
                    }
                }
                docs.insert(uri.clone(), text);
                send(json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": diags}}));
                return;
            }
            "textDocument/definition" => {
                let word = word();
                let found = docs.iter().find_map(|(u, text)| {
                    let (line, col) = uses(text, &format!("fn {word}")).first().copied()?;
                    Some(json!({"uri": u, "range": range(line, col + 3, word.len())}))
                });
                found.map_or(Value::Null, |l| json!([l]))
            }
            "textDocument/hover" => {
                let word = word();
                if word.is_empty() {
                    Value::Null
                } else {
                    json!({"contents": {"kind": "markdown", "value": format!("```rust\nfn {word}()\n```\n\nAbout {word}.\n")}})
                }
            }
            "textDocument/references" => {
                let word = word();
                let all: Vec<Value> = docs
                    .iter()
                    .flat_map(|(u, text)| uses(text, &word).into_iter().map(move |(l, c)| (u.clone(), l, c)))
                    .map(|(u, l, c)| json!({"uri": u, "range": range(l, c, word.len())}))
                    .collect();
                json!(all)
            }
            "textDocument/rename" => {
                let word = word();
                let new = p["newName"].as_str().unwrap();
                let changes: Vec<Value> = docs
                    .iter()
                    .filter(|(_, text)| !uses(text, &word).is_empty())
                    .map(|(u, text)| {
                        let edits: Vec<Value> =
                            uses(text, &word).into_iter().map(|(l, c)| json!({"range": range(l, c, word.len()), "newText": new})).collect();
                        json!({"textDocument": {"uri": u, "version": null}, "edits": edits})
                    })
                    .collect();
                json!({"documentChanges": changes})
            }
            "textDocument/completion" => json!({"isIncomplete": false, "items": [
                {"label": "alpha_one", "sortText": "b", "detail": "fn()"},
                {"label": "alpha_two", "sortText": "a", "insertText": "alpha_two"},
                {"label": "beta"},
            ]}),
            "shutdown" => Value::Null,
            _ => return,
        };
        if let Some(id) = m.get("id") {
            send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
    });
}

/// An editor with the fake server looking after a new project directory
/// holding `files`.
fn lsp_ed(name: &str, files: &[(&str, &str)]) -> (Editor, Receiver<Event>, Log, std::path::PathBuf) {
    let dir = temp_dir(name);
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let (mut e, rx) = shell_ed("");
    let (server_in, editor_out) = std::io::pipe().unwrap();
    let (editor_in, server_out) = std::io::pipe().unwrap();
    let log = Log::default();
    let server_log = log.clone();
    std::thread::spawn(move || fake_server(server_in, server_out, server_log));
    assert_eq!(e.lsp_attach("rust", "fake", dir.clone(), editor_in, editor_out), Some(0));
    (e, rx, log, dir)
}

/// Deliver events until `done` holds.
fn pump(e: &mut Editor, rx: &Receiver<Event>, done: impl Fn(&Editor) -> bool) {
    while !done(e) {
        let ev = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the server did not answer");
        e.handle(ev);
    }
}

/// Wait until the server has received a message that `want` accepts.
fn sent(log: &Log, want: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..1000 {
        if let Some(m) = log.lock().unwrap().iter().rev().find(|m| want(m)) {
            return m.clone();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the server never got the message");
}

fn method(name: &'static str) -> impl Fn(&Value) -> bool {
    move |m| m["method"] == name
}

#[test]
fn lsp_reports_problems() {
    let (mut e, rx, log, dir) = lsp_ed("lsp-diag", &[("a.rs", "fn main() {\n    BAD;\n    WARN; HINT;\n}\n")]);
    let file = dir.join("a.rs");
    e.handle(Event::Resize(160, 24));
    e.open(&file);
    e.feed("<Esc>");
    pump(&mut e, &rx, |e| e.diags(&file).len() == 2);
    let open = sent(&log, method("textDocument/didOpen"));
    assert_eq!(open["params"]["textDocument"]["languageId"], "rust");
    assert_eq!(open["params"]["textDocument"]["uri"], to_uri(&file));

    // Line numbers are marked, the status line counts, and the problem
    // on the cursor's line is described when there is nothing else to say.
    let f = render::render(&e);
    assert_eq!(f.row(2)[0..3].iter().map(|c| c.style.fg).collect::<Vec<_>>(), [Some(167); 3]);
    assert_eq!(f.row(3)[2].style.fg, Some(222));
    assert_eq!(f.row(1)[2].style.fg, Some(87));
    assert!(f.line(23).ends_with("1 err  1 warn  rust lsp  25%"), "{}", f.line(23));
    e.feed("j");
    assert!(render::render(&e).line(23).contains("  bad thing here  "));

    e.feed("gg]d");
    assert_eq!(cur(&e), (1, 4));
    assert_eq!(e.msg, Some(("[1/2] bad thing here".to_string(), false)));
    e.feed("]d");
    assert_eq!(cur(&e), (2, 4));
    e.feed("]d");
    assert_eq!(e.msg, Some(("No more problems below".to_string(), true)));
    e.feed("[d");
    assert_eq!(cur(&e), (1, 4));

    // All problems go on the jump list, errors first.
    e.feed("G<Space>d");
    assert_eq!(e.places.iter().map(|p| (p.line, p.col, p.text.as_str())).collect::<Vec<_>>(), [
        (1, 4, "bad thing here"),
        (2, 4, "careful now")
    ]);
    assert_eq!(cur(&e), (1, 4));
    e.feed("<Space>j");
    assert_eq!(cur(&e), (2, 4));

    // Edits reach the server, and its new report replaces the old one.
    e.feed("ggjccfine();<Esc>");
    pump(&mut e, &rx, |e| e.diags(&file).len() == 1);
    // Each change sends the whole text with a rising version number.
    let fixed = "fn main() {\n    fine();\n    WARN; HINT;\n}\n";
    let change = sent(&log, |m| m["params"]["contentChanges"][0]["text"] == fixed);
    assert!(change["params"]["textDocument"]["version"].as_i64() > Some(1));
    e.feed(":w<CR>");
    sent(&log, method("textDocument/didSave"));
    e.feed(":bd<CR>");
    sent(&log, method("textDocument/didClose"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lsp_definition_hover_and_back() {
    let a = "fn helper() {}\n\nfn main() {\n    /* 😀 */ helper();\n}\n";
    let (mut e, rx, log, dir) = lsp_ed("lsp-def", &[("a.rs", a), ("b.rs", "fn other() {\n    helper();\n}\n")]);
    // Before a file has a server, the keys say so.
    e.feed("gd");
    assert_eq!(e.msg, Some(("No language server for this file".to_string(), true)));

    e.open(&dir.join("a.rs"));
    e.feed("4Gfh");
    assert_eq!(cur(&e), (3, 12));
    e.feed("gd");
    pump(&mut e, &rx, |e| e.cur().line == 0);
    assert_eq!(cur(&e), (0, 3));
    // Columns are sent in UTF-16 units: the emoji counts as two.
    let asked = sent(&log, method("textDocument/definition"));
    assert_eq!(asked["params"]["position"], json!({"line": 3, "character": 13}));
    e.feed("<C-o>");
    assert_eq!(cur(&e), (3, 12));
    e.feed("<C-o>");
    assert_eq!(e.msg, Some(("Nowhere to go back to".to_string(), true)));

    // Across files, and back again.
    e.open(&dir.join("b.rs"));
    e.feed("jw");
    e.feed("gd");
    pump(&mut e, &rx, |e| e.buf().name().ends_with("a.rs"));
    assert_eq!(cur(&e), (0, 3));
    e.feed("<C-o>");
    assert!(e.buf().name().ends_with("b.rs"));
    assert_eq!(cur(&e), (1, 4));

    e.feed("K");
    pump(&mut e, &rx, |e| e.panel.is_some());
    assert_eq!(e.panel.as_ref().unwrap().lines, ["fn helper()", "", "About helper."]);
    let f = render::render(&e);
    assert_eq!(f.line(20), " fn helper()");
    assert_eq!(f.line(22), " About helper.");
    e.feed("q");
    assert!(e.panel.is_none());

    // Nothing there: an error, not a jump.
    e.feed("gggd");
    pump(&mut e, &rx, |e| e.msg.is_some());
    assert_eq!(e.msg, Some(("No definition found".to_string(), true)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lsp_references_and_rename() {
    let files = [
        ("a.rs", "fn helper() {}\n\nfn main() {\n    helper();\n}\n"),
        ("b.rs", "fn other() {\n    helper(); helper();\n}\n"),
        ("c.rs", "fn third() { helper() }\n"),
    ];
    let (mut e, rx, _log, dir) = lsp_ed("lsp-refs", &files);
    e.open(&dir.join("b.rs"));
    e.open(&dir.join("a.rs"));
    e.feed("4Gw");
    e.feed("gr");
    pump(&mut e, &rx, |e| !e.places.is_empty());
    let places: Vec<(String, usize, usize)> =
        e.places.iter().map(|p| (p.path.file_name().unwrap().to_string_lossy().into_owned(), p.line, p.col)).collect();
    let expect = [("a.rs", 0, 3), ("a.rs", 3, 4), ("b.rs", 1, 4), ("b.rs", 1, 14), ("c.rs", 0, 13)];
    assert_eq!(places, expect.map(|(f, l, c)| (f.to_string(), l, c)));
    assert_eq!(e.places[4].text, "fn third() { helper() }");
    assert_eq!(e.msg.as_ref().unwrap().0, "5 references in 3 files: <Space>j and <Space>k walk them");
    // The walk starts from the reference under the cursor.
    assert_eq!(e.place_at, Some(1));
    e.feed("<Space>j");
    assert!(e.buf().name().ends_with("b.rs"));
    assert_eq!(cur(&e), (1, 4));
    e.feed("<Space>k");
    assert_eq!(cur(&e), (3, 4));

    // F2 offers the current name; the answer edits every file, open or not.
    e.feed("<F2>");
    assert_eq!(e.cmd.as_ref().map(|c| c.text.as_str()), Some("rename helper"));
    e.feed("<C-w>assist<CR>");
    pump(&mut e, &rx, |e| e.msg.is_some());
    assert_eq!(e.msg.as_ref().unwrap().0, "Renamed 5 places in 3 files; :wa saves them");
    assert_eq!(text(&e), "fn assist() {}\n\nfn main() {\n    assist();\n}");
    let b = e.bufs.iter().find(|b| b.name().ends_with("b.rs")).unwrap();
    assert_eq!(b.rope.to_string(), "fn other() {\n    assist(); assist();\n}\n");
    let c = e.bufs.iter().find(|b| b.name().ends_with("c.rs")).unwrap();
    assert_eq!(c.rope.to_string(), "fn third() { assist() }\n");
    assert!(c.modified());
    assert_eq!(std::fs::read_to_string(dir.join("c.rs")).unwrap(), "fn third() { helper() }\n");
    // One undo takes back the whole rename in a file.
    e.feed("u");
    assert_eq!(text(&e), "fn helper() {}\n\nfn main() {\n    helper();\n}");
    e.feed(":rename<CR>");
    assert_eq!(e.msg, Some(("Usage: :rename newname".to_string(), true)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lsp_completion() {
    let (mut e, rx, log, dir) = lsp_ed("lsp-complete", &[("a.rs", "fn main() {\n    al\n}\n")]);
    e.open(&dir.join("a.rs"));
    e.feed("jA<C-n>");
    pump(&mut e, &rx, |e| e.complete.is_some());
    // Candidates that fit what was typed, in the server's order; the
    // first one goes straight into the text.
    let c = e.complete.as_ref().unwrap();
    assert_eq!(c.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["alpha_two", "alpha_one"]);
    assert_eq!(e.buf().line_string(1), "    alpha_two");
    assert_eq!(cur(&e), (1, 13));
    let f = render::render(&e);
    assert_eq!(f.line(3), "  3 }   alpha_two");
    assert!(f.line(4).ends_with("    alpha_one fn()"));
    assert_eq!(f.row(3)[8].style.bg, Some(250));
    assert_eq!(f.row(4)[8].style.bg, Some(239));

    e.feed("<C-n>");
    assert_eq!(e.buf().line_string(1), "    alpha_one");
    // Past the end is what was typed; Ctrl-p goes the other way.
    e.feed("<C-n>");
    assert_eq!(e.buf().line_string(1), "    al");
    e.feed("<C-p>");
    assert_eq!(e.buf().line_string(1), "    alpha_one");
    // Any other key keeps the choice and closes the list.
    e.feed("(");
    assert!(e.complete.is_none());
    assert_eq!(e.buf().line_string(1), "    alpha_one(");
    e.feed("<Esc>");

    // The whole insert, completion included, repeats with `.`.
    e.feed("ob<C-n>");
    pump(&mut e, &rx, |e| e.complete.is_some());
    e.feed("<Esc>.");
    assert_eq!(e.buf().line_string(2), "        beta");
    assert_eq!(e.buf().line_string(3), "        beta");
    assert!(e.complete.is_none());

    // An answer that arrives after the cursor moved on is dropped.
    let before = log.lock().unwrap().len();
    e.feed("oal<C-n>x");
    sent(&log, |m| m["method"] == "textDocument/completion" && m["id"].as_u64() > Some(3));
    assert!(log.lock().unwrap().len() > before);
    while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
        e.handle(ev);
    }
    assert!(e.complete.is_none());
    assert_eq!(e.buf().line_string(4), "        alx");
    e.feed("<Esc>");
    // Nothing fits: say so.
    e.feed("ozz<C-n>");
    pump(&mut e, &rx, |e| e.msg.is_some());
    assert_eq!(e.msg, Some(("No completions".to_string(), true)));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lsp_server_going_away_is_reported() {
    let (mut e, rx, _log, dir) = lsp_ed("lsp-dead", &[("a.rs", "fn main() {}\n")]);
    e.open(&dir.join("a.rs"));
    e.feed("<Esc>");
    pump(&mut e, &rx, |e| e.lsp_state() == Some(true));
    assert!(render::render(&e).line(23).contains("rust lsp "));
    e.feed("ODIE<Esc>");
    pump(&mut e, &rx, |e| e.lsp[0].dead);
    assert_eq!(e.msg, Some(("fake stopped".to_string(), true)));
    assert_eq!(e.lsp_state(), None);
    // Editing goes on as before, and the keys explain themselves.
    e.feed("K");
    assert_eq!(e.msg, Some(("No language server for this file".to_string(), true)));
    e.feed("dd");
    assert_eq!(text(&e), "fn main() {}");

    // Files with no server installed are left alone.
    let (mut e, _rx) = shell_ed("");
    e.open(&dir.join("a.rs"));
    e.feed("<Esc>");
    assert!(e.lsp.is_empty());
    assert_eq!(e.lsp_state(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn uris_round_trip() {
    let path = std::path::Path::new("/tmp/a b/ünï#1.rs");
    assert_eq!(to_uri(path), "file:///tmp/a%20b/%C3%BCn%C3%AF%231.rs");
    assert_eq!(from_uri(&to_uri(path)).as_deref(), Some(path));
    assert_eq!(from_uri("https://example.com/x"), None);
}

#[test]
fn server_edits_that_replace_the_whole_file() {
    let dir = temp_dir("lsp-whole");
    let file = dir.join("a.py");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    let mut e = Editor::new();
    e.open(&file);
    // Some servers answer a rename with one edit from the first line to
    // the line after the last.
    let range = json!({"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 0}});
    let edit = |text: &str| json!({"changes": {to_uri(&file): [{"range": range, "newText": text}]}});
    assert_eq!(e.apply_edit(&edit("uno\ndos\n")), (1, 1));
    assert_eq!(e.buf().rope.to_string(), "uno\ndos\n");
    // The text always keeps its final newline.
    e.apply_edit(&edit("x"));
    assert_eq!(e.buf().rope.to_string(), "x\n");
    // Several edits in one file are applied without disturbing each other.
    e.apply_edit(&json!({"changes": {to_uri(&file): [
        {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "<"},
        {"range": {"start": {"line": 0, "character": 1}, "end": {"line": 0, "character": 1}}, "newText": ">"},
    ]}}));
    assert_eq!(e.buf().rope.to_string(), "<x>\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

// ----- terminal pane -----------------------------------------------------

/// A terminal pane running plain `sh` with a known prompt.
fn term_ed() -> (Editor, Receiver<Event>) {
    let (mut e, rx) = shell_ed("text");
    e.open_terminal(Some(("/bin/sh".into(), vec![])));
    assert!(e.term_open && e.terminal.is_some(), "{:?}", e.msg);
    (e, rx)
}

/// Deliver events until the terminal's screen satisfies `done`.
fn term_until(e: &mut Editor, rx: &Receiver<Event>, done: impl Fn(&[String]) -> bool) -> Vec<String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Some(t) = &e.terminal {
            let text = t.text();
            if done(&text) {
                return text;
            }
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let ev = rx.recv_timeout(left).unwrap_or_else(|_| panic!("terminal never got there: {:?}", e.terminal.as_ref().map(|t| t.text())));
        e.handle(ev);
    }
}

fn has(text: &[String], what: &str) -> bool {
    text.iter().any(|l| l.contains(what))
}

/// Type a line into the pane: the text as a paste, which may hold any
/// characters, then Enter as a key (a shell does not run a pasted
/// newline).
fn term_type(e: &mut Editor, text: &str) {
    e.handle(Event::Paste(text.trim_end_matches('\n').to_string()));
    if text.ends_with('\n') {
        e.feed("<CR>");
    }
}

#[test]
fn terminal_runs_a_shell_that_keeps_its_state() {
    let (mut e, rx) = term_ed();
    // 12 rows of an 80x24 screen go to the pane, under a title row.
    assert_eq!(e.term_size(), (80, 11));
    term_type(&mut e, "cd /tmp && X=4$((1+1))\n");
    term_type(&mut e, "echo \"got-$X in $PWD\"\n");
    term_until(&mut e, &rx, |t| has(t, "got-42 in /tmp"));
    // Keys go to the shell, not the editor.
    e.feed("echo dd-ok<CR>");
    term_until(&mut e, &rx, |t| t.iter().any(|l| l == "dd-ok"));
    assert_eq!(text(&e), "text");

    let f = render::render(&e);
    assert!(f.line(11).starts_with(" terminal"));
    assert!(f.line(11).ends_with("Ctrl-\\ hides"));
    assert!((12..23).any(|y| f.line(y) == "dd-ok"));
    assert!(f.line(23).starts_with(" TERMINAL "));
    assert!(f.cursor.is_some_and(|(_, y)| (12..23).contains(&y)));

    // Ctrl-\ hides the pane and hands the keys back; the shell lives on.
    e.feed("<C-\\>");
    assert!(!e.term_open && e.terminal.is_some());
    assert!(render::render(&e).line(23).starts_with(" NORMAL "));
    e.feed("x");
    assert_eq!(text(&e), "ext");
    e.feed(":term<CR>");
    assert!(e.term_open);
    term_type(&mut e, "echo \"still-$X\"\n");
    term_until(&mut e, &rx, |t| has(t, "still-42"));

    // When the shell exits the pane goes away; the next one is new.
    let first = e.terminal.as_ref().unwrap().id;
    term_type(&mut e, "exit\n");
    while e.terminal.is_some() {
        e.handle(rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the shell did not exit"));
    }
    assert!(!e.term_open);
    assert_eq!(e.msg.as_ref().unwrap().0, "The shell exited");
    e.open_terminal(Some(("/bin/sh".into(), vec![])));
    assert!(e.terminal.as_ref().unwrap().id > first);
    term_type(&mut e, "echo \"new-[$X]\"\n");
    term_until(&mut e, &rx, |t| has(t, "new-[]"));
}

#[test]
fn terminal_draws_colours_and_follows_the_screen_size() {
    let (mut e, rx) = term_ed();
    term_type(&mut e, "printf '\\033[31mred\\033[0m \\033[1;48;5;22mbg\\033[0m \\033[38;2;1;2;3mrgb\\033[0m \\033[7mrev\\033[0m\\n'; stty size\n");
    let seen = term_until(&mut e, &rx, |t| has(t, "11 80"));
    let y = 12 + seen.iter().position(|l| l == "red bg rgb rev").unwrap();
    let f = render::render(&e);
    let row = f.row(y);
    assert_eq!((row[0].ch, row[0].style.fg), ('r', Some(1)));
    assert_eq!((row[4].style.bg, row[4].style.bold), (Some(22), true));
    assert_eq!(row[7].style.rgb.0, Some((1, 2, 3)));
    assert_eq!((row[11].style.fg, row[11].style.bg), (Some(render::NORMAL_BG), Some(250)));
    assert_eq!((row[3].style.fg, row[3].style.bg), (None, None));

    // The shell is told when the screen changes size.
    e.handle(Event::Resize(60, 40));
    assert_eq!(e.term_size(), (60, 19));
    term_type(&mut e, "stty size\n");
    term_until(&mut e, &rx, |t| has(t, "19 60"));
}

#[test]
fn terminal_scrollback_and_full_screen_programs() {
    let (mut e, rx) = term_ed();
    term_type(&mut e, "seq 1 200; echo end-of-seq\n");
    term_until(&mut e, &rx, |t| t.iter().any(|l| l == "end-of-seq"));
    // PgUp looks back through what scrolled away; typing returns.
    e.feed("<PageUp><PageUp>");
    let back = e.terminal.as_ref().unwrap().text();
    assert!(back.iter().any(|l| l == "175") && !back.iter().any(|l| l == "end-of-seq"));
    assert!(render::render(&e).line(11).contains("lines back"));
    assert_eq!(render::render(&e).cursor, None);
    e.feed("<PageDown><PageDown>");
    assert!(e.terminal.as_ref().unwrap().text().iter().any(|l| l == "end-of-seq"));
    e.feed("<PageUp>");
    term_type(&mut e, "echo back-at-the-bottom\n");
    term_until(&mut e, &rx, |t| has(t, "back-at-the-bottom") && t.iter().any(|l| l == "back-at-the-bottom"));

    // A program on the alternate screen gets the whole pane and its own
    // keys, and the shell's screen comes back when it ends.
    term_type(&mut e, "printf '\\033[?1049h\\033[2J\\033[HALT-SCREEN'; read -r line; printf '\\033[?1049l'; echo \"read:$line\"\n");
    let alt = term_until(&mut e, &rx, |t| has(t, "ALT-SCREEN") && !has(t, "back-at-the-bottom"));
    assert_eq!(alt[0], "ALT-SCREEN");
    e.feed("<PageUp>typed<CR>");
    let after = term_until(&mut e, &rx, |t| t.iter().any(|l| l.starts_with("read:") && l.ends_with("typed")));
    assert!(has(&after, "back-at-the-bottom") && after[0] != "ALT-SCREEN");
}

#[test]
fn terminal_key_encoding() {
    use crate::key::Key;
    use crate::term::encode;
    assert_eq!(encode(Key::Char('é'), false), "é".as_bytes());
    assert_eq!(encode(Key::Ctrl('c'), false), [3]);
    assert_eq!(encode(Key::Ctrl(' '), false), [0]);
    assert_eq!(encode(Key::Esc, false), [0x1b]);
    assert_eq!(encode(Key::Enter, false), b"\r");
    assert_eq!(encode(Key::Backspace, false), [0x7f]);
    assert_eq!(encode(Key::Up, false), b"\x1b[A");
    assert_eq!(encode(Key::Up, true), b"\x1bOA");
    assert_eq!(encode(Key::End, true), b"\x1bOF");
    assert_eq!(encode(Key::Delete, false), b"\x1b[3~");
    assert_eq!(encode(Key::F(1), false), b"\x1bOP");
    assert_eq!(encode(Key::F(5), false), b"\x1b[15~");
    assert_eq!(encode(Key::F(12), false), b"\x1b[24~");
}
