//! Language server client. Each server is a child process spoken to over
//! its stdin and stdout; what it sends arrives as `Event::Lsp`, so the
//! editor never waits on it.

use crate::buffer::{Buffer, Pos};
use crate::editor::{Editor, Event, Mode};
use crate::insert::Ins;
use crate::panel::{Panel, Place};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

/// One message from a server, or `None` when it has gone away.
#[derive(Clone, Debug)]
pub struct LspMsg {
    pub server: usize,
    pub body: Option<Value>,
}

/// How to run the server for a language.
struct Spec {
    lang: &'static str,
    /// The name the protocol uses for the language.
    id: &'static str,
    /// Commands to try, in order; the first one found on `PATH` is used.
    commands: &'static [&'static [&'static str]],
    /// Files that mark the top of a project.
    markers: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    Spec { lang: "rust", id: "rust", commands: &[&["rust-analyzer"]], markers: &["Cargo.toml"] },
    Spec {
        lang: "python",
        id: "python",
        commands: &[&["pyright-langserver", "--stdio"], &["basedpyright-langserver", "--stdio"], &["pylsp"]],
        markers: &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt"],
    },
    Spec { lang: "go", id: "go", commands: &[&["gopls"]], markers: &["go.mod"] },
    Spec { lang: "c", id: "c", commands: &[&["clangd"]], markers: &["compile_commands.json", "Makefile"] },
    Spec {
        lang: "javascript",
        id: "javascript",
        commands: &[&["typescript-language-server", "--stdio"]],
        markers: &["package.json"],
    },
    Spec {
        lang: "haskell",
        id: "haskell",
        commands: &[&["haskell-language-server-wrapper", "--lsp"]],
        markers: &["stack.yaml", "cabal.project", "hie.yaml"],
    },
    Spec { lang: "bash", id: "shellscript", commands: &[&["bash-language-server", "start"]], markers: &[] },
];

/// A problem a server reported. `character` is in the protocol's units
/// (UTF-16), as sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub line: usize,
    pub character: usize,
    pub error: bool,
    pub text: String,
}

/// What a pending request was for.
enum Want {
    Init,
    Definition,
    Hover,
    References,
    Rename,
    Completion { path: PathBuf, pos: Pos, version: u64, forward: bool },
}

/// What the server has been told about one open file.
struct Doc {
    /// The protocol's own version counter.
    n: i64,
    version: u64,
    saved: u64,
}

pub struct Server {
    pub lang: &'static str,
    /// The program's name, for messages.
    pub name: String,
    pub root: PathBuf,
    out: Sender<String>,
    child: Option<Child>,
    /// The last thing it wrote to stderr.
    stderr: Arc<Mutex<String>>,
    /// It has answered `initialize`.
    pub ready: bool,
    pub dead: bool,
    next_id: u64,
    pending: HashMap<u64, Want>,
    /// Messages held back until it is ready.
    queue: Vec<Value>,
    docs: HashMap<PathBuf, Doc>,
    pub diags: HashMap<PathBuf, Vec<Diag>>,
}

/// The completion list open in insert mode.
pub struct Complete {
    /// Column where the word being completed starts.
    pub start: usize,
    /// What was typed before completion began.
    pub prefix: String,
    pub items: Vec<Item>,
    /// `None` is the typed text itself.
    pub sel: Option<usize>,
}

pub struct Item {
    pub label: String,
    pub text: String,
    pub detail: String,
}

pub fn frame(v: &Value) -> String {
    let body = v.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

/// Read `Content-Length` framed messages until the stream ends.
pub fn read_messages(reader: impl Read, mut each: impl FnMut(Value)) {
    let mut r = BufReader::new(reader);
    loop {
        let mut len = None;
        loop {
            let mut line = String::new();
            match r.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse::<usize>().ok();
            }
        }
        let Some(len) = len else { return };
        let mut body = vec![0; len];
        if r.read_exact(&mut body).is_err() {
            return;
        }
        if let Ok(v) = serde_json::from_slice(&body) {
            each(v);
        }
    }
}

pub fn to_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for &b in path.to_string_lossy().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| rest.get(i + 1..i + 3)).flatten();
        if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// Column in the protocol's UTF-16 units for a char column of `line`.
fn utf16_col(line: &str, col: usize) -> usize {
    line.chars().take(col).map(char::len_utf16).sum()
}

/// Char column for a UTF-16 column of `line`.
fn char_col(line: &str, character: usize) -> usize {
    let mut units = 0;
    for (i, c) in line.chars().enumerate() {
        if units >= character {
            return i;
        }
        units += c.len_utf16();
    }
    line.chars().count()
}

fn lsp_pos(b: &Buffer, p: Pos) -> Value {
    json!({"line": p.line, "character": utf16_col(&b.line_string(p.line), p.col)})
}

fn buf_pos(b: &Buffer, v: &Value) -> Pos {
    let line = (v["line"].as_u64().unwrap_or(0) as usize).min(b.last_line());
    Pos::new(line, char_col(&b.line_string(line), v["character"].as_u64().unwrap_or(0) as usize))
}

/// Char index for a protocol position. A line past the last one means
/// the very end of the text, after the final newline.
fn buf_idx(b: &Buffer, v: &Value) -> usize {
    if v["line"].as_u64().unwrap_or(0) as usize > b.last_line() { b.len() } else { b.idx(buf_pos(b, v)) }
}

fn which(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// The project a file belongs to: the nearest directory above it holding
/// one of the language's marker files, else the git repository, else the
/// file's own directory.
fn find_root(path: &Path, markers: &[&str]) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("/"));
    let found = |names: &[&str]| dir.ancestors().find(|d| names.iter().any(|n| d.join(n).exists())).map(Path::to_path_buf);
    found(markers).or_else(|| found(&[".git"])).unwrap_or_else(|| dir.to_path_buf())
}

/// Locations in any of the shapes servers answer with.
fn locations(v: &Value) -> Vec<(PathBuf, usize, usize)> {
    let list = match v {
        Value::Array(a) => a.clone(),
        Value::Object(_) => vec![v.clone()],
        _ => Vec::new(),
    };
    list.iter()
        .filter_map(|l| {
            let uri = l.get("uri").or_else(|| l.get("targetUri"))?.as_str()?;
            let start = &l.get("range").or_else(|| l.get("targetSelectionRange"))?["start"];
            Some((from_uri(uri)?, start["line"].as_u64()? as usize, start["character"].as_u64()? as usize))
        })
        .collect()
}

fn hover_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(hover_text).collect::<Vec<_>>().join("\n\n"),
        Value::Object(o) => o.get("value").and_then(Value::as_str).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

impl Server {
    fn send(&mut self, v: Value) {
        let _ = self.out.send(frame(&v));
    }

    fn notify(&mut self, method: &str, params: Value) {
        let v = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if self.ready {
            self.send(v);
        } else {
            self.queue.push(v);
        }
    }

    fn request(&mut self, method: &str, params: Value, want: Want) {
        self.next_id += 1;
        self.pending.insert(self.next_id, want);
        let v = json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params});
        if self.ready || method == "initialize" {
            self.send(v);
        } else {
            self.queue.push(v);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Ask it to leave, give it a moment, then make sure.
        if !self.dead {
            self.send(json!({"jsonrpc": "2.0", "id": 0, "method": "shutdown"}));
            self.send(json!({"jsonrpc": "2.0", "method": "exit"}));
        }
        if let Some(child) = &mut self.child {
            for _ in 0..20 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Editor {
    // ----- servers -------------------------------------------------------

    /// Talk to a server over the given streams. Returns its index.
    pub fn lsp_attach(
        &mut self,
        lang: &'static str,
        name: &str,
        root: PathBuf,
        reader: impl Read + Send + 'static,
        mut writer: impl Write + Send + 'static,
    ) -> Option<usize> {
        let events = self.events.clone()?;
        let id = self.lsp.len();
        let (out, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for msg in rx {
                if writer.write_all(msg.as_bytes()).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            read_messages(reader, |v| {
                let _ = events.send(Event::Lsp(LspMsg { server: id, body: Some(v) }));
            });
            let _ = events.send(Event::Lsp(LspMsg { server: id, body: None }));
        });
        let mut server = Server {
            lang,
            name: name.to_string(),
            root: root.clone(),
            out,
            child: None,
            stderr: Arc::default(),
            ready: false,
            dead: false,
            next_id: 0,
            pending: HashMap::new(),
            queue: Vec::new(),
            docs: HashMap::new(),
            diags: HashMap::new(),
        };
        let uri = to_uri(&root);
        let folder = root.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        server.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "clientInfo": {"name": "vx", "version": env!("CARGO_PKG_VERSION")},
                "rootUri": uri,
                "workspaceFolders": [{"uri": uri, "name": folder}],
                "capabilities": {
                    "general": {"positionEncodings": ["utf-16"]},
                    "workspace": {"configuration": true, "workspaceEdit": {"documentChanges": true}},
                    "textDocument": {
                        "synchronization": {"didSave": true},
                        "publishDiagnostics": {},
                        "hover": {"contentFormat": ["plaintext", "markdown"]},
                        "definition": {"linkSupport": false},
                        "references": {},
                        "rename": {},
                        "completion": {"completionItem": {"snippetSupport": false}},
                    },
                },
            }),
            Want::Init,
        );
        self.lsp.push(server);
        Some(id)
    }

    /// Start the server program for a language, if one is installed.
    fn lsp_start(&mut self, spec: &Spec, root: PathBuf) -> Option<usize> {
        let cmd = spec.commands.iter().find(|c| which(c[0]))?;
        let mut child = Command::new(cmd[0])
            .args(&cmd[1..])
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        let (stdin, stdout, stderr) = (child.stdin.take()?, child.stdout.take()?, child.stderr.take()?);
        let id = self.lsp_attach(spec.lang, cmd[0], root, stdout, stdin)?;
        let last = self.lsp[id].stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    *last.lock().unwrap() = line;
                }
            }
        });
        self.lsp[id].child = Some(child);
        Some(id)
    }

    /// The server looking after a file, started on first use.
    fn lsp_server(&mut self, path: &Path, lang: &str) -> Option<usize> {
        if let Some(&known) = self.lsp_files.get(path) {
            return known.filter(|&i| !self.lsp[i].dead);
        }
        let found = SPECS.iter().find(|s| s.lang == lang).and_then(|spec| {
            let root = find_root(path, spec.markers);
            let running = self.lsp.iter().position(|s| s.lang == lang && s.root == root);
            running.or_else(|| if self.lsp_auto { self.lsp_start(spec, root) } else { None })
        });
        self.lsp_files.insert(path.to_path_buf(), found);
        found.filter(|&i| !self.lsp[i].dead)
    }

    /// Tell servers about files that were opened, changed, saved or
    /// closed since the last call.
    pub fn lsp_sync(&mut self) {
        if self.events.is_none() {
            return;
        }
        for b in 0..self.bufs.len() {
            let Some(path) = self.bufs[b].path.clone() else { continue };
            let Some(lang) = self.bufs[b].syntax.as_ref().map(|s| s.lang.name) else { continue };
            let Some(s) = self.lsp_server(&path, lang) else { continue };
            let (buf, server) = (&self.bufs[b], &mut self.lsp[s]);
            let uri = to_uri(&path);
            match server.docs.get_mut(&path) {
                None => {
                    server.docs.insert(path, Doc { n: 1, version: buf.version, saved: buf.saved });
                    let id = SPECS.iter().find(|s| s.lang == lang).map_or(lang, |s| s.id);
                    let doc = json!({"uri": uri, "languageId": id, "version": 1, "text": buf.rope.to_string()});
                    server.notify("textDocument/didOpen", json!({"textDocument": doc}));
                }
                Some(doc) => {
                    let (changed, saved) = (doc.version != buf.version, doc.saved != buf.saved);
                    if changed {
                        doc.n += 1;
                        doc.version = buf.version;
                    }
                    doc.saved = buf.saved;
                    let n = doc.n;
                    if changed {
                        // The whole text every time: simple, and every server takes it.
                        server.notify(
                            "textDocument/didChange",
                            json!({"textDocument": {"uri": uri, "version": n}, "contentChanges": [{"text": buf.rope.to_string()}]}),
                        );
                    }
                    if saved {
                        server.notify("textDocument/didSave", json!({"textDocument": {"uri": uri}}));
                    }
                }
            }
        }
        let bufs = &self.bufs;
        for server in &mut self.lsp {
            let open = |p: &PathBuf| bufs.iter().any(|b| b.path.as_ref() == Some(p));
            let gone: Vec<PathBuf> = server.docs.keys().filter(|p| !open(p)).cloned().collect();
            for path in gone {
                server.docs.remove(&path);
                server.notify("textDocument/didClose", json!({"textDocument": {"uri": to_uri(&path)}}));
            }
        }
    }

    /// The server for the focused buffer and the cursor as the protocol
    /// wants it, with the server's copy of the text brought up to date.
    fn lsp_here(&mut self) -> Option<(usize, Value)> {
        self.lsp_sync();
        let path = self.buf().path.clone();
        let lang = self.buf().syntax.as_ref().map(|s| s.lang.name);
        let server = path.as_ref().zip(lang).and_then(|(p, l)| self.lsp_server(p, l));
        let (Some(path), Some(s)) = (path, server) else {
            self.error("No language server for this file");
            return None;
        };
        let params = json!({"textDocument": {"uri": to_uri(&path)}, "position": lsp_pos(self.buf(), self.cur())});
        Some((s, params))
    }

    /// The focused buffer's server: none, starting or ready.
    pub fn lsp_state(&self) -> Option<bool> {
        let s = (*self.lsp_files.get(self.buf().path.as_ref()?)?)?;
        (!self.lsp[s].dead).then_some(self.lsp[s].ready)
    }

    // ----- what the keys do ----------------------------------------------

    pub fn lsp_definition(&mut self) {
        if let Some((s, params)) = self.lsp_here() {
            self.lsp[s].request("textDocument/definition", params, Want::Definition);
        }
    }

    pub fn lsp_hover(&mut self) {
        if let Some((s, params)) = self.lsp_here() {
            self.lsp[s].request("textDocument/hover", params, Want::Hover);
        }
    }

    pub fn lsp_references(&mut self) {
        if let Some((s, mut params)) = self.lsp_here() {
            params["context"] = json!({"includeDeclaration": true});
            self.lsp[s].request("textDocument/references", params, Want::References);
        }
    }

    pub fn lsp_rename(&mut self, name: &str) {
        if name.is_empty() {
            return self.error("Usage: :rename newname");
        }
        if let Some((s, mut params)) = self.lsp_here() {
            params["newName"] = json!(name);
            self.lsp[s].request("textDocument/rename", params, Want::Rename);
        }
    }

    /// Ctrl-n and Ctrl-p in insert mode: ask for completions, or move
    /// through the list that is showing.
    pub fn complete_key(&mut self, forward: bool) {
        if self.complete.is_some() {
            return self.complete_move(forward);
        }
        if let Some((s, params)) = self.lsp_here() {
            let want = Want::Completion {
                path: self.buf().path.clone().unwrap_or_default(),
                pos: self.cur(),
                version: self.buf().version,
                forward,
            };
            self.lsp[s].request("textDocument/completion", params, want);
        }
    }

    /// Select the next or previous candidate and put it in the text.
    fn complete_move(&mut self, forward: bool) {
        let col = self.cur().col;
        let Some(c) = &mut self.complete else { return };
        let n = c.items.len();
        c.sel = match (c.sel, forward) {
            (None, true) => Some(0),
            (None, false) => Some(n - 1),
            (Some(i), true) if i + 1 < n => Some(i + 1),
            (Some(i), false) if i > 0 => Some(i - 1),
            _ => None,
        };
        let text = c.sel.map_or(c.prefix.clone(), |i| c.items[i].text.clone());
        let ins = Ins::Replace(col.saturating_sub(c.start), text);
        self.do_insert(&ins);
        self.ins.rec.push(ins);
    }

    /// Where the cursor was before the last jump to a definition.
    pub fn go_back(&mut self) {
        let Some((path, pos)) = self.back.pop() else { return self.error("Nowhere to go back to") };
        self.open(&path);
        if self.buf().path.as_deref() == Some(path.as_path()) {
            self.set_cur(pos);
            self.msg = None;
        }
    }

    // ----- diagnostics ---------------------------------------------------

    /// Problems reported for a file, in line order.
    pub fn diags(&self, path: &Path) -> Vec<&Diag> {
        let mut all: Vec<&Diag> = self.lsp.iter().filter_map(|s| s.diags.get(path)).flatten().collect();
        all.sort_by_key(|d| (d.line, d.character));
        all
    }

    /// `]d` and `[d`: the next or previous problem in this file.
    pub fn diag_jump(&mut self, forward: bool, count: usize) {
        let Some(path) = self.buf().path.clone() else { return self.error("No problems reported in this file") };
        let cur = self.cur();
        let spots: Vec<(Pos, String)> = self
            .diags(&path)
            .iter()
            .map(|d| (buf_pos(self.buf(), &json!({"line": d.line, "character": d.character})), d.text.clone()))
            .collect();
        if spots.is_empty() {
            return self.error("No problems reported in this file");
        }
        let mut at = None;
        for _ in 0..count.max(1) {
            let from = at.map_or(cur, |i: usize| spots[i].0);
            let next = if forward {
                spots.iter().position(|(p, _)| (p.line, p.col) > (from.line, from.col))
            } else {
                spots.iter().rposition(|(p, _)| (p.line, p.col) < (from.line, from.col))
            };
            match next {
                Some(i) => at = Some(i),
                None => break,
            }
        }
        match at {
            Some(i) => {
                self.set_cur(spots[i].0);
                self.info(format!("[{}/{}] {}", i + 1, spots.len(), spots[i].1));
            }
            None => self.error(if forward { "No more problems below" } else { "No more problems above" }),
        }
    }

    /// Put every reported problem on the jump list, errors first, and go
    /// to the first one.
    pub fn diag_list(&mut self) {
        let mut all: Vec<(bool, PathBuf, usize, usize, String)> = Vec::new();
        for s in &self.lsp {
            for (path, diags) in &s.diags {
                all.extend(diags.iter().map(|d| (!d.error, path.clone(), d.line, d.character, d.text.clone())));
            }
        }
        all.sort();
        all.dedup();
        if all.is_empty() {
            return self.info("No problems reported");
        }
        let mut cache = HashMap::new();
        self.places = all
            .into_iter()
            .map(|(_, path, line, character, text)| {
                let mut place = self.place(&path, line, character, &mut cache);
                place.text = text;
                place
            })
            .collect();
        self.place_at = None;
        self.jump(true);
    }

    /// A jump-list entry for a location a server named.
    fn place(&self, path: &Path, line: usize, character: usize, cache: &mut HashMap<PathBuf, Vec<String>>) -> Place {
        let text = match self.bufs.iter().find(|b| b.path.as_deref() == Some(path)) {
            Some(b) if line <= b.last_line() => b.line_string(line),
            Some(_) => String::new(),
            None => {
                let lines = cache.entry(path.to_path_buf()).or_insert_with(|| {
                    std::fs::read_to_string(path).map(|t| t.lines().map(String::from).collect()).unwrap_or_default()
                });
                lines.get(line).cloned().unwrap_or_default()
            }
        };
        Place { path: path.to_path_buf(), line, col: char_col(&text, character), text: text.trim().to_string() }
    }

    // ----- messages from servers -----------------------------------------

    pub fn lsp_event(&mut self, msg: LspMsg) {
        let s = msg.server;
        if s >= self.lsp.len() {
            return;
        }
        let Some(v) = msg.body else {
            let server = &mut self.lsp[s];
            if !server.dead {
                server.dead = true;
                let why = server.stderr.lock().unwrap().clone();
                let text = format!("{} stopped{}{why}", server.name, if why.is_empty() { "" } else { ": " });
                self.error(text);
            }
            return;
        };
        let method = v.get("method").and_then(Value::as_str);
        match (v.get("id"), method) {
            // The server asking us something: it must get an answer.
            (Some(id), Some(method)) => {
                let result = match method {
                    "workspace/configuration" => {
                        let n = v["params"]["items"].as_array().map_or(0, Vec::len);
                        json!(vec![Value::Null; n])
                    }
                    "workspace/applyEdit" => {
                        self.apply_edit(&v["params"]["edit"]);
                        json!({"applied": true})
                    }
                    _ => Value::Null,
                };
                self.lsp[s].send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            (Some(id), None) => {
                let Some(want) = id.as_u64().and_then(|i| self.lsp[s].pending.remove(&i)) else { return };
                if let Some(err) = v.get("error") {
                    // Answers overtaken by an edit are not worth a message.
                    let code = err["code"].as_i64().unwrap_or(0);
                    if matches!(want, Want::Init) {
                        self.lsp[s].dead = true;
                    }
                    if code != -32801 && code != -32800 {
                        self.error(format!("{}: {}", self.lsp[s].name, err["message"].as_str().unwrap_or("request failed")));
                    }
                    return;
                }
                self.lsp_answer(s, want, &v["result"]);
            }
            (None, Some("textDocument/publishDiagnostics")) => {
                let Some(path) = v["params"]["uri"].as_str().and_then(from_uri) else { return };
                let mut diags: Vec<Diag> = v["params"]["diagnostics"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|d| {
                        // Errors and warnings only; hints are too noisy.
                        let severity = d["severity"].as_u64().unwrap_or(1);
                        let start = &d["range"]["start"];
                        (severity <= 2).then(|| Diag {
                            line: start["line"].as_u64().unwrap_or(0) as usize,
                            character: start["character"].as_u64().unwrap_or(0) as usize,
                            error: severity == 1,
                            text: d["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string(),
                        })
                    })
                    .collect();
                diags.sort_by_key(|d| (d.line, d.character));
                if diags.is_empty() {
                    self.lsp[s].diags.remove(&path);
                } else {
                    self.lsp[s].diags.insert(path, diags);
                }
            }
            _ => {}
        }
    }

    fn lsp_answer(&mut self, s: usize, want: Want, result: &Value) {
        match want {
            Want::Init => {
                let server = &mut self.lsp[s];
                server.ready = true;
                server.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                for v in std::mem::take(&mut server.queue) {
                    server.send(v);
                }
            }
            Want::Definition => {
                let found = locations(result);
                let Some((path, line, character)) = found.first().cloned() else {
                    return self.error("No definition found");
                };
                if let Some(from) = self.buf().path.clone() {
                    self.back.push((from, self.cur()));
                }
                let mut cache = HashMap::new();
                self.open(&path);
                if self.buf().path.as_deref() != Some(path.as_path()) {
                    self.back.pop();
                    return;
                }
                let place = self.place(&path, line, character, &mut cache);
                self.set_cur(Pos::new(place.line, place.col));
                self.msg = None;
                if found.len() > 1 {
                    // Several candidates: the rest go on the jump list.
                    self.places = found.iter().map(|(p, l, c)| self.place(p, *l, *c, &mut cache)).collect();
                    self.place_at = Some(0);
                    self.info(format!("[1/{}] {}", found.len(), place.text));
                }
            }
            Want::Hover => {
                let text = hover_text(&result["contents"]);
                let mut lines: Vec<String> =
                    text.lines().filter(|l| !l.trim_start().starts_with("```")).map(|l| l.trim_end().to_string()).collect();
                lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
                while lines.last().is_some_and(String::is_empty) {
                    lines.pop();
                }
                while lines.first().is_some_and(String::is_empty) {
                    lines.remove(0);
                }
                if lines.is_empty() {
                    return self.error("Nothing to show for this");
                }
                // Long text starts at its top.
                let scroll = lines.len().saturating_sub(self.overlay_rows());
                self.panel = Some(Panel { title: "about".to_string(), lines, scroll, diff: false });
            }
            Want::References => {
                let mut found = locations(result);
                found.sort();
                found.dedup();
                if found.is_empty() {
                    return self.error("No references found");
                }
                let mut cache = HashMap::new();
                self.places = found.iter().map(|(p, l, c)| self.place(p, *l, *c, &mut cache)).collect();
                // Start from the reference the cursor is on.
                let (here, cur) = (self.buf().path.clone(), self.cur());
                self.place_at =
                    self.places.iter().rposition(|p| Some(&p.path) == here.as_ref() && p.line == cur.line && p.col <= cur.col);
                let files = found.iter().map(|f| &f.0).collect::<std::collections::HashSet<_>>().len();
                let n = found.len();
                self.info(format!(
                    "{n} reference{} in {files} file{}: <Space>j and <Space>k walk them",
                    if n == 1 { "" } else { "s" },
                    if files == 1 { "" } else { "s" }
                ));
            }
            Want::Rename => {
                let (edits, files) = self.apply_edit(result);
                if edits == 0 {
                    return self.error("Nothing was renamed");
                }
                self.info(format!(
                    "Renamed {edits} place{} in {files} file{}; :wa saves them",
                    if edits == 1 { "" } else { "s" },
                    if files == 1 { "" } else { "s" }
                ));
            }
            Want::Completion { path, pos, version, forward } => {
                // Too late if anything moved while the server was thinking.
                let same = self.mode == Mode::Insert
                    && self.buf().path.as_deref() == Some(path.as_path())
                    && self.cur() == pos
                    && self.buf().version == version;
                if !same {
                    return;
                }
                let line: Vec<char> = self.buf().line_string(pos.line).chars().collect();
                let start = (0..pos.col).rev().take_while(|&i| line[i].is_alphanumeric() || line[i] == '_').last().unwrap_or(pos.col);
                let prefix: String = line[start..pos.col].iter().collect();
                let lower = prefix.to_lowercase();
                let list = result.get("items").unwrap_or(result).as_array().cloned().unwrap_or_default();
                let mut items: Vec<(String, Item)> = list
                    .iter()
                    .filter_map(|i| {
                        let label = i["label"].as_str()?.trim().to_string();
                        let filter = i["filterText"].as_str().unwrap_or(&label);
                        if !filter.to_lowercase().starts_with(&lower) {
                            return None;
                        }
                        let text = i["textEdit"]["newText"].as_str().or_else(|| i["insertText"].as_str()).unwrap_or(&label);
                        let detail = i["detail"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string();
                        let sort = i["sortText"].as_str().unwrap_or(&label).to_string();
                        Some((sort, Item { label: label.clone(), text: text.to_string(), detail }))
                    })
                    .collect();
                items.sort_by(|a, b| a.0.cmp(&b.0));
                items.truncate(200);
                if items.is_empty() {
                    return self.error("No completions");
                }
                let items = items.into_iter().map(|(_, i)| i).collect();
                self.complete = Some(Complete { start, prefix, items, sel: None });
                self.complete_move(forward);
            }
        }
    }

    /// Apply a server's edit across files. Files not open yet are loaded
    /// as buffers and left unsaved. Returns edits made and files touched.
    pub fn apply_edit(&mut self, edit: &Value) -> (usize, usize) {
        let mut files: Vec<(PathBuf, Vec<Value>)> = Vec::new();
        if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
            for c in changes.iter().filter(|c| c.get("kind").is_none()) {
                if let (Some(path), Some(edits)) = (c["textDocument"]["uri"].as_str().and_then(from_uri), c["edits"].as_array()) {
                    files.push((path, edits.clone()));
                }
            }
        } else if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
            for (uri, edits) in changes {
                if let (Some(path), Some(edits)) = (from_uri(uri), edits.as_array()) {
                    files.push((path, edits.clone()));
                }
            }
        }
        let (mut count, mut touched) = (0, 0);
        let focused = self.win().buf;
        let cursor = self.cur();
        for (path, edits) in files {
            let b = match self.bufs.iter().position(|b| b.path.as_deref() == Some(path.as_path())) {
                Some(b) => b,
                None => match Buffer::open(&path) {
                    Ok((buf, false)) => {
                        self.bufs.push(buf);
                        self.bufs.len() - 1
                    }
                    _ => continue,
                },
            };
            let buf = &mut self.bufs[b];
            let mut list: Vec<(usize, usize, &str)> = edits
                .iter()
                .map(|e| {
                    (buf_idx(buf, &e["range"]["start"]), buf_idx(buf, &e["range"]["end"]), e["newText"].as_str().unwrap_or(""))
                })
                .collect();
            // Last edit first, so earlier positions stay valid.
            list.sort_by(|a, b| b.0.cmp(&a.0));
            buf.begin_undo(if b == focused { cursor } else { buf.saved_cursor });
            for (start, end, text) in &list {
                // New text goes in first: removing up to the end of the
                // buffer puts a final newline back on its own.
                let n = text.chars().count();
                if n > 0 {
                    buf.insert(*start, text);
                }
                if end > start {
                    buf.remove(start + n, end + n);
                }
            }
            // An edit that reached the end must leave the final newline.
            if buf.len() == 0 || buf.ch(buf.len() - 1) != '\n' {
                buf.insert(buf.len(), "\n");
            }
            if self.mode != Mode::Insert || b != focused {
                buf.end_undo();
            }
            count += list.len();
            touched += 1;
        }
        (count, touched)
    }
}
