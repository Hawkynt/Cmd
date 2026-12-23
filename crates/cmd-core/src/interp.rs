//! The interpreter: batch frames, the read–expand–parse–execute loop, control flow and the
//! execution of the tree phase 2 builds.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Cursor, Read, Write};
use std::rc::Rc;

use crate::argv::{split_batch_args, split_program_args, split_program_args_quoted};
use crate::ast::*;
use crate::codepage::CodePage;
use crate::env::Environment;
use crate::expand::{self, Expander};
use crate::host::*;
use crate::parse::{self, Line, ParseError, is_delim};
use crate::winpath;

/// How deep CALLs may nest before batch processing is aborted, as cmd aborts it.
pub const MAX_FRAMES: usize = 700;

/// Which interpreter is being emulated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// cmd.exe: command extensions on by default.
    Cmd,
    /// COMMAND.COM: no extensions, no delayed expansion.
    Command,
}

/// How the interpreter starts.
#[derive(Clone, Debug)]
pub struct Options {
    pub dialect: Dialect,
    pub extensions: bool,
    pub delayed: bool,
    pub echo: bool,
    /// What `%CMDCMDLINE%` reports.
    pub command_line: String,
}

impl Default for Options {
    fn default() -> Self {
        Self { dialect: Dialect::Cmd, extensions: true, delayed: false, echo: true, command_line: String::new() }
    }
}

/// A loaded batch file and its labels.
#[derive(Debug)]
pub struct Script {
    /// The full Windows path.
    pub path: String,
    pub lines: Vec<String>,
    labels: Vec<(usize, String)>,
    /// The file as read, so that `CHCP` can decode it again in another code page.
    bytes: Option<Rc<[u8]>>,
}

impl Script {
    /// Builds a script from its text. Line endings may be CRLF or LF; a leading `#!` line is
    /// blanked so a batch file can carry a shebang.
    pub fn from_text(path: &str, text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
        if text.ends_with('\n') {
            lines.pop();
        }
        if lines.first().is_some_and(|l| l.starts_with("#!")) {
            lines[0].clear();
        }
        let labels = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let t = l.trim_start_matches(|c: char| is_delim(c) || c == '@');
                let name = t.strip_prefix(':')?;
                Some((i, label_name(name)))
            })
            .collect();
        Self { path: path.to_string(), lines, labels, bytes: None }
    }

    /// Builds a script from a file's bytes, decoding each line that is not UTF-8 in `page` (spec
    /// §3, phase 0).
    pub fn from_bytes(path: &str, bytes: Rc<[u8]>, page: CodePage) -> Self {
        let text = crate::codepage::decode(&bytes, page);
        Self { bytes: Some(bytes), ..Self::from_text(path, &text) }
    }

    /// The line of label `name`, searching from `from` to the end and then from the top.
    pub fn find_label(&self, name: &str, from: usize) -> Option<usize> {
        let name = label_name(name);
        let after = self.labels.iter().find(|(i, l)| *i >= from && *l == name);
        let before = || self.labels.iter().find(|(_, l)| *l == name);
        after.or_else(before).map(|(i, _)| *i)
    }

    /// The line of label `name` the way COMMAND.COM finds it (`TBATCH2.ASM`, `GOTO`): from the top,
    /// comparing at most 8 characters case-insensitively; a label shorter than 8 must be followed by
    /// a blank or the line end in the file.
    pub fn find_dos_label(&self, name: &str) -> Option<usize> {
        let wanted: Vec<char> = name.trim_start_matches(':').chars().take(8).flat_map(char::to_uppercase).collect();
        if wanted.is_empty() {
            return None;
        }
        self.lines.iter().position(|line| {
            let Some(rest) = line.trim_start_matches(is_delim).strip_prefix(':') else { return false };
            let mut file = rest.trim_start_matches(is_delim).chars().flat_map(char::to_uppercase);
            wanted.iter().all(|&c| file.next() == Some(c))
                && (wanted.len() >= 8 || file.next().is_none_or(|c| c <= ' '))
        })
    }
}

/// A label as compared: up to the first delimiter, upper-cased.
fn label_name(text: &str) -> String {
    let text = text.trim_start_matches(':');
    let end = text.find(|c: char| is_delim(c) || "&|<>+:".contains(c)).unwrap_or(text.len());
    text[..end].to_uppercase()
}

/// UTF-16LE text without its mark; what is no text becomes U+FFFD.
pub fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Decodes a batch file: UTF-8 when it is valid, otherwise byte-per-character.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// The three standard streams of a command.
#[derive(Clone)]
pub struct Io {
    pub stdin: Source,
    pub stdout: Sink,
    pub stderr: Sink,
    /// Set inside a pipe whose stages run concurrently: programs are started without waiting and
    /// collected here, to be waited for once the whole pipe is running.
    pub background: Option<Rc<RefCell<Vec<ChildId>>>>,
}

impl std::fmt::Debug for Io {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Io")
    }
}

impl Io {
    pub fn console() -> Self {
        Self { stdin: Source::Console, stdout: Sink::Console, stderr: Sink::ConsoleErr, background: None }
    }

    /// Whether `other` reads and writes the same streams: a redirection makes new ones.
    fn same_streams(&self, other: &Io) -> bool {
        let sink = |a: &Sink, b: &Sink| match (a, b) {
            (Sink::Console, Sink::Console) | (Sink::ConsoleErr, Sink::ConsoleErr) | (Sink::Null, Sink::Null) => true,
            (Sink::File(x), Sink::File(y)) => Rc::ptr_eq(x, y),
            (Sink::Buffer(x), Sink::Buffer(y)) => Rc::ptr_eq(x, y),
            _ => false,
        };
        let source = match (&self.stdin, &other.stdin) {
            (Source::Console, Source::Console) | (Source::Null, Source::Null) => true,
            (Source::File(x), Source::File(y)) => x == y,
            (Source::Bytes(x), Source::Bytes(y)) => Rc::ptr_eq(x, y),
            (Source::Stream(x), Source::Stream(y)) => Rc::ptr_eq(x, y),
            _ => false,
        };
        source && sink(&self.stdout, &other.stdout) && sink(&self.stderr, &other.stderr)
    }
}

/// What a command asks of the code running it.
#[derive(Clone, Debug)]
pub enum Flow {
    Next,
    Goto(String),
    /// `GOTO :EOF` or `EXIT /B`: leave the current batch frame.
    Return,
    /// `EXIT`: end the interpreter.
    Exit(i32),
    /// A syntax error or a missing label: all batch processing stops.
    Abort,
    /// A batch file run without CALL replaces the running one, writing where the line that ran it
    /// was redirected.
    Chain {
        script: Rc<Script>,
        arg0: String,
        args: String,
        io: Io,
    },
}

struct Frame {
    script: Rc<Script>,
    pos: usize,
    args: Vec<String>,
    all_args: String,
    locals_base: usize,
    /// How many FOR variables were active at the CALL: those are the caller's, visible in this
    /// frame only inside a FOR body of its own (spec §5.1).
    for_base: usize,
    /// `%0` still names the script itself (no SHIFT has moved it).
    arg0_is_script: bool,
    /// The streams the frame's lines run against: those the CALL (or the line running the batch
    /// file) was given, so `call x.bat >log` redirects all that x.bat prints (spec §5.1).
    io: Io,
    /// The frame's batch file was named without CALL on a redirected line: when it ends, all batch
    /// processing ends (recorded from cmd.exe).
    ends_batch: bool,
}

#[derive(Clone)]
struct LocalState {
    env: Environment,
    delayed: bool,
    extensions: bool,
    cwd: String,
    drive_cwds: HashMap<char, String>,
}

/// The interpreter, over any [`Host`].
pub struct Interpreter<H: Host> {
    pub host: H,
    pub env: Environment,
    pub(crate) cwd: String,
    pub(crate) drive_cwds: HashMap<char, String>,
    pub echo: bool,
    pub(crate) delayed: bool,
    pub(crate) extensions: bool,
    pub(crate) dialect: Dialect,
    pub errorlevel: i32,
    /// Success of the last command, for `&&` and `||`.
    pub(crate) last_code: i32,
    /// The code of the last command of the batch file that ended last (what `cmd /c x.bat` returns).
    batch_end_code: i32,
    /// How many pipes are running, and whether a stage of one was an unknown command.
    pipe_depth: usize,
    pipe_unknown: bool,
    /// What `cmd /c` returns when it is not ERRORLEVEL (see `run_line`).
    top_code: Option<i32>,
    frames: Vec<Frame>,
    locals: Vec<LocalState>,
    pub(crate) for_vars: Vec<(char, String)>,
    pub(crate) dir_stack: Vec<String>,
    /// Drives `PUSHD` put a UNC share on, with the depth of the directory stack that pushed them.
    pub(crate) pushd_shares: Vec<(usize, char)>,
    pub(crate) command_line: String,
    rng: Cell<u32>,
    exit: Option<i32>,
    /// `ASSOC`: lower-case extension → (extension as set, file type).
    pub(crate) associations: BTreeMap<String, (String, String)>,
    /// `FTYPE`: lower-case file type → (file type as set, open command).
    pub(crate) file_types: BTreeMap<String, (String, String)>,
    /// A write found the reading end of a pipe closed (the sink's identity): everything writing
    /// on that side stops until the side ends.
    broken_pipe: Option<usize>,
    /// What the resident programs (`SHARE`, `APPEND`, `DOSKEY`, …) and `MODE` were told.
    pub(crate) residents: crate::applets::Residents,
    /// The OEM code page `CHCP` selected; `None` while it reports 65001 (spec §3, phase 0).
    pub(crate) code_page: Option<CodePage>,
    /// The OEM code page when `CHCP` selected none: `CMD_CODEPAGE`, else 437.
    default_code_page: CodePage,
}

impl<H: Host> Interpreter<H> {
    /// A new interpreter in `cwd` (a Windows path) with the given environment.
    pub fn new(mut host: H, env: Environment, cwd: &str, options: Options) -> Self {
        let seed = host.random() | 1;
        let extensions = options.extensions && options.dialect == Dialect::Cmd;
        let mut me = Self {
            host,
            env,
            cwd: winpath::normalize(cwd),
            drive_cwds: HashMap::new(),
            echo: options.echo,
            delayed: options.delayed && extensions,
            extensions,
            dialect: options.dialect,
            errorlevel: 0,
            last_code: 0,
            batch_end_code: 0,
            pipe_depth: 0,
            pipe_unknown: false,
            top_code: None,
            frames: Vec::new(),
            locals: Vec::new(),
            for_vars: Vec::new(),
            dir_stack: Vec::new(),
            pushd_shares: Vec::new(),
            command_line: options.command_line,
            rng: Cell::new(seed),
            exit: None,
            associations: BTreeMap::new(),
            file_types: BTreeMap::new(),
            broken_pipe: None,
            residents: Default::default(),
            code_page: None,
            default_code_page: CodePage::Cp437,
        };
        if let Some(page) =
            me.env.get("CMD_CODEPAGE").and_then(|n| n.trim().parse().ok()).and_then(CodePage::from_number)
        {
            me.default_code_page = page;
        }
        crate::builtins::seed_associations(&mut me);
        if me.env.get("PROMPT").is_none() {
            me.env.set("PROMPT", "$P$G");
        }
        if me.env.get("PATHEXT").is_none() {
            me.env.set("PATHEXT", ".COM;.EXE;.BAT;.CMD");
        }
        me
    }

    /// The current directory.
    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// The exit code once `EXIT` ran.
    pub fn exit_requested(&self) -> Option<i32> {
        self.exit
    }

    // ------------------------------------------------------------------ entry points

    /// Runs a batch file (Windows path) with its parameters; returns the exit code.
    pub fn run_batch(&mut self, path: &str, arg0: &str, args: &str) -> i32 {
        let full = self.abs(path);
        let script = match self.load_script(&full) {
            Some(s) => s,
            None => {
                self.errln_console("The system cannot find the file specified.");
                return 1;
            }
        };
        match self.call_batch(script, 0, arg0, args, &Io::console()) {
            Flow::Exit(code) => {
                self.exit = Some(code);
                code
            }
            // A batch file that runs off its end returns the code of its last command, not
            // ERRORLEVEL: one ending in ECHO returns 0 (recorded from cmd.exe, spec §5.3).
            _ => self.batch_end_code,
        }
    }

    /// Runs one command line in command-line mode (`/C`, `/K`, the prompt).
    pub fn run_line(&mut self, text: &str) -> i32 {
        self.top_code = None;
        let expanded = expand::percent(text, false, self);
        match parse::parse_line_as(&expanded, self.dialect == Dialect::Command) {
            Ok(line) => {
                let flow = self.exec(&line.node, &Io::console());
                self.finish_top_flow(flow);
            }
            Err(e) => {
                self.errln_console(&e.to_string());
                self.errorlevel = 255;
            }
        }
        // `cmd /c x.bat` returns the batch file's last command's code, `cmd /c unknown` returns 1
        // (ERRORLEVEL is 9009 there), anything else ERRORLEVEL (recorded from cmd.exe).
        self.exit.or(self.top_code).unwrap_or(self.errorlevel)
    }

    fn finish_top_flow(&mut self, flow: Flow) {
        match flow {
            Flow::Exit(code) => self.exit = Some(code),
            Flow::Chain { script, arg0, args, io } => {
                if let Flow::Exit(code) = self.call_batch(script, 0, &arg0, &args, &io) {
                    self.exit = Some(code);
                }
            }
            _ => {}
        }
    }

    /// The interactive prompt: reads, runs and repeats until EXIT or end of input.
    pub fn repl(&mut self) -> i32 {
        loop {
            if self.echo {
                let prompt = format!("{}{}", self.host.newline(), self.render_prompt());
                self.host.console_write(false, prompt.as_bytes());
            }
            let Some(mut text) = self.host.console_edit_line(&self.cwd) else { break };
            // An interrupt while the line was typed belongs to the line editor, not to the line.
            self.host.take_interrupt();
            while parse::parse_line(&expand::percent(&text, false, self)) == Err(ParseError::Incomplete) {
                self.host.console_write(false, b"More? ");
                match self.host.console_read_line() {
                    Some(more) => {
                        text.push('\n');
                        text.push_str(&more);
                    }
                    None => break,
                }
            }
            // DOSKEY macros apply to what is typed at the prompt only.
            let lines = crate::applets::expand_macro(&self.residents.macros, &text).unwrap_or_else(|| vec![text]);
            for line in lines {
                self.run_line(&line);
                if let Some(code) = self.exit {
                    return code;
                }
            }
        }
        self.errorlevel
    }

    // ------------------------------------------------------------------ batch frames

    pub(crate) fn load_script(&mut self, full: &str) -> Option<Rc<Script>> {
        let bytes = self.host.read_file(full).ok()?;
        let path = self.host.canonicalize(full).unwrap_or_else(|| full.to_string());
        Some(Rc::new(Script::from_bytes(&path, bytes.into(), self.oem_code_page())))
    }

    /// Selects the OEM code page (`CHCP`; `None` for 65001) and decodes the running batch files
    /// again in it, as cmd.exe reads each line only when it gets to it.
    pub(crate) fn set_code_page(&mut self, page: Option<CodePage>) {
        self.code_page = page;
        let page = self.oem_code_page();
        for frame in &mut self.frames {
            if let Some(bytes) = &frame.script.bytes {
                frame.script = Rc::new(Script::from_bytes(&frame.script.path, bytes.clone(), page));
            }
        }
    }

    /// The bytes `text` is written as to `sink`: a file or pipe gets the code page `CHCP` selected,
    /// everything else UTF-8 (spec §3, phase 0).
    fn text_bytes<'a>(&self, sink: &Sink, text: &'a str) -> std::borrow::Cow<'a, [u8]> {
        match (sink, self.code_page) {
            // The terminal is the console: it gets Unicode whatever the code page (spec §3).
            (Sink::File(f), Some(page)) if !text.is_ascii() && !f.borrow().is_terminal() => {
                crate::codepage::encode(text, page).into()
            }
            _ => text.as_bytes().into(),
        }
    }

    /// The OEM code page a line that is not UTF-8 is read in: the one `CHCP` selected, else
    /// `CMD_CODEPAGE`, else 437 (spec §3, phase 0).
    pub(crate) fn oem_code_page(&self) -> CodePage {
        self.code_page.unwrap_or(self.default_code_page)
    }

    /// Decodes a file read as text (a batch file, `CONFIG.SYS`, a FOR /F file): each line UTF-8
    /// when it is valid UTF-8, else in the OEM code page.
    pub(crate) fn decode_file(&self, bytes: &[u8]) -> String {
        crate::codepage::decode(bytes, self.oem_code_page())
    }

    pub(crate) fn in_batch(&self) -> bool {
        !self.frames.is_empty()
    }

    /// Runs `script` from line `start` as a new frame (CALL, or the top-level batch), its lines
    /// against `io`.
    pub(crate) fn call_batch(&mut self, script: Rc<Script>, start: usize, arg0: &str, args: &str, io: &Io) -> Flow {
        if self.frames.len() >= MAX_FRAMES {
            let msg = format!(
                "******  B A T C H   R E C U R S I O N  exceeds STACK limits ******\nRecursion Count={}, Stack Usage=90 percent\n******       B A T C H   PROCESSING IS   A B O R T E D      ******",
                self.frames.len()
            );
            self.errln_console(&msg);
            return Flow::Abort;
        }
        let io = self.frame_io(io);
        let mut argv = vec![arg0.to_string()];
        argv.extend(split_batch_args(args));
        let is_label = arg0.starts_with(':');
        self.frames.push(Frame {
            script,
            pos: start,
            args: argv,
            all_args: args.trim_start_matches(is_delim).to_string(),
            locals_base: self.locals.len(),
            for_base: self.for_vars.len(),
            arg0_is_script: !is_label,
            io: io.clone(),
            ends_batch: false,
        });
        let for_base = self.for_vars.len();
        let flow = self.run_frame();
        self.batch_end_code = self.last_code;
        if self.frames.len() == 1 {
            self.top_code = Some(self.last_code);
        }
        self.for_vars.truncate(for_base);
        let frame = self.frames.pop().expect("frame");
        while self.locals.len() > frame.locals_base {
            self.endlocal();
        }
        self.last_code = self.errorlevel;
        match flow {
            Flow::Exit(_) | Flow::Abort => flow,
            _ => Flow::Next,
        }
    }

    /// The streams a new frame runs against: in cmd those of the line that started it; COMMAND.COM
    /// keeps its caller's, a redirection on that line only creating the file (recorded from MS-DOS
    /// 6.22).
    fn frame_io(&self, io: &Io) -> Io {
        match self.frames.last() {
            Some(caller) if self.dialect == Dialect::Command => caller.io.clone(),
            None if self.dialect == Dialect::Command => Io::console(),
            _ => io.clone(),
        }
    }

    /// How a frame that reached its end leaves: back to its caller, or, chained from a redirected
    /// line, out of all batch processing.
    fn frame_end(&self) -> Flow {
        if self.frames.last().is_some_and(|f| f.ends_batch) { Flow::Abort } else { Flow::Next }
    }

    fn run_frame(&mut self) -> Flow {
        loop {
            let Some(read) = self.read_logical() else { return self.frame_end() };
            let (line, _text) = match read {
                Ok(x) => x,
                // COMMAND.COM reports the line and goes on with the next one (recorded from MS-DOS 6.22).
                Err(e) if self.dialect == Dialect::Command => {
                    let msg = if let ParseError::Message(m) = &e { m.clone() } else { "Syntax error".into() };
                    self.errln_console(&msg);
                    continue;
                }
                Err(e) => {
                    self.errln_console(&e.to_string());
                    // A batch file stopped by a syntax error ends cmd /c with 255 (recorded from cmd.exe).
                    self.errorlevel = 255;
                    self.last_code = 255;
                    return Flow::Abort;
                }
            };
            let io = self.frames.last().expect("frame").io.clone();
            if self.echo && !line.quiet {
                // COMMAND.COM shows the line as read; cmd.exe re-renders the parsed command.
                let shown = if self.dialect == Dialect::Command { _text } else { crate::render::render(&line.node) };
                self.echo_command(&shown, &io);
            }
            match self.exec(&line.node, &io) {
                Flow::Next => {}
                Flow::Goto(label) => {
                    let frame = self.frames.last_mut().expect("frame");
                    let dos = self.dialect == Dialect::Command;
                    let found = if dos {
                        frame.script.find_dos_label(&label)
                    } else {
                        frame.script.find_label(&label, frame.pos)
                    };
                    match found {
                        Some(i) => frame.pos = i + 1,
                        None => {
                            self.errln_console(&if dos {
                                "Label not found".to_string()
                            } else {
                                format!("The system cannot find the batch label specified - {label}")
                            });
                            self.errorlevel = 1;
                            self.last_code = 1;
                            return Flow::Abort;
                        }
                    }
                }
                Flow::Return => return self.frame_end(),
                f @ (Flow::Exit(_) | Flow::Abort) => return f,
                Flow::Chain { script, arg0, args, io } => {
                    while self.locals.len() > self.frames.last().expect("frame").locals_base {
                        self.endlocal();
                    }
                    let frame = self.frames.last_mut().expect("frame");
                    let mut argv = vec![arg0];
                    argv.extend(split_batch_args(&args));
                    frame.script = script;
                    frame.pos = 0;
                    frame.args = argv;
                    frame.all_args = args.trim_start_matches(is_delim).to_string();
                    frame.arg0_is_script = true;
                    if self.dialect == Dialect::Cmd {
                        let frame = self.frames.last_mut().expect("frame");
                        frame.ends_batch |= !io.same_streams(&frame.io);
                        frame.io = io;
                    }
                }
            }
        }
    }

    /// Reads the next logical line of the current frame: percent-expands each physical line,
    /// joins caret continuations and keeps appending lines while a block is open.
    fn read_logical(&mut self) -> Option<Result<(Line, String), ParseError>> {
        let mut buf = String::new();
        loop {
            let frame = self.frames.last()?;
            if frame.pos >= frame.script.lines.len() {
                return if buf.is_empty() { None } else { Some(Ok((Line { node: Node::Empty, quiet: true }, buf))) };
            }
            let script = frame.script.clone();
            let mut pos = frame.pos;
            let phase1 = |me: &Self, line: &str| expand::percent_checked(line, true, me);
            let mut text = match phase1(self, &script.lines[pos]) {
                Ok(t) => t,
                Err(e) => {
                    self.frames.last_mut().expect("frame").pos = pos + 1;
                    return Some(Err(ParseError::Message(e.to_string())));
                }
            };
            pos += 1;
            while ends_with_continuation(&text) {
                text.pop();
                if pos >= script.lines.len() {
                    break;
                }
                let next = match phase1(self, &script.lines[pos]) {
                    Ok(t) => t,
                    Err(e) => {
                        self.frames.last_mut().expect("frame").pos = pos + 1;
                        return Some(Err(ParseError::Message(e.to_string())));
                    }
                };
                // The caret escapes the first character of the next line (`^` + `&…` stays text).
                if !next.is_empty() {
                    text.push('^');
                }
                text.push_str(&next);
                pos += 1;
            }
            self.frames.last_mut().expect("frame").pos = pos;
            buf.push_str(&text);
            match parse::parse_line_as(&buf, self.dialect == Dialect::Command) {
                Ok(line) => return Some(Ok((line, buf))),
                Err(ParseError::Incomplete) => buf.push('\n'),
                Err(e) => return Some(Err(e)),
            }
        }
    }

    /// ECHO ON shows each run of a FOR body, its variables filled in.
    fn echo_for_body(&mut self, body: &Node) {
        if self.echo && !matches!(body, Node::Simple(s) if s.quiet) && self.in_batch() {
            let text = expand::for_vars(&crate::render::render(body), self.active_for_vars(), self);
            let io = self.frames.last().expect("in a batch file").io.clone();
            self.echo_command(&text, &io);
        }
    }

    /// Ctrl+C in a batch file: `Terminate batch job (Y/N)?` on the console until Y or N; true for
    /// Y, or when the console has no more input (spec §8, "Interrupting a batch file").
    fn ask_terminate(&mut self) -> bool {
        let nl = self.host.newline();
        // COMMAND.COM's message 224 (COMMAND.SKL, MS-DOS 4.0): CR LF, then the question.
        let question = if self.dialect == Dialect::Command {
            format!("{nl}Terminate batch job (Y/N)?")
        } else {
            "Terminate batch job (Y/N)? ".to_string()
        };
        loop {
            self.host.console_write(false, question.as_bytes());
            let answer = match self.host.console_read_key(None) {
                Key::Pressed(c) if c.eq_ignore_ascii_case(&'y') => Some(true),
                Key::Pressed(c) if c.eq_ignore_ascii_case(&'n') => Some(false),
                Key::Pressed(_) => None,
                Key::TimedOut | Key::End => Some(true),
            };
            let shown = match answer {
                Some(true) => format!("Y{nl}"),
                Some(false) => format!("N{nl}"),
                None => nl.to_string(),
            };
            self.host.console_write(false, shown.as_bytes());
            if let Some(yes) = answer {
                return yes;
            }
        }
    }

    /// Shows a command about to run (ECHO ON), where the frame's output goes.
    fn echo_command(&mut self, text: &str, io: &Io) {
        let nl = self.host.newline();
        let shown = text.trim_start().replace('\n', nl);
        let line = format!("{nl}{}{shown}{nl}", self.render_prompt());
        if matches!(io.stdout, Sink::Console) {
            self.host.console_write(false, line.as_bytes());
        } else {
            self.out(io, &line);
        }
    }

    /// Expands the PROMPT codes (`$P$G` and friends).
    /// The prompt `PROMPT` describes. COMMAND knows MS-DOS 6.22's codes only (`$Q $$ $T $D $P $V
    /// $N $G $L $B $_ $E $H`, `$H` erasing with BS SPACE BS) and without PROMPT shows the drive and
    /// `>`; cmd adds `$S $A $C $F $+ $M`. `$H` is BS SPACE BS in both. An unknown code shows nothing
    /// in COMMAND and ends the prompt in cmd (recorded from MS-DOS 6.22 and cmd.exe).
    pub fn render_prompt(&self) -> String {
        let dos = self.dialect == Dialect::Command;
        let spec = self.env.get("PROMPT").unwrap_or(if dos { "$N$G" } else { "$P$G" }).to_string();
        let mut out = String::new();
        let mut chars = spec.chars();
        while let Some(c) = chars.next() {
            if c != '$' {
                out.push(c);
                continue;
            }
            let code = chars.next().map(|c| c.to_ascii_uppercase());
            if dos && code.is_some_and(|c| "SACF+M".contains(c)) {
                continue;
            }
            match code {
                Some('P') => out.push_str(&self.cwd),
                Some('G') => out.push('>'),
                Some('L') => out.push('<'),
                Some('B') => out.push('|'),
                Some('Q') => out.push('='),
                Some('S') => out.push(' '),
                Some('_') => out.push_str(self.host.newline()),
                Some('$') => out.push('$'),
                Some('N') => out.push(winpath::drive_of(&self.cwd).unwrap_or('C')),
                Some('D') => out.push_str(&self.date_string()),
                Some('T') => out.push_str(&self.time_string()),
                Some('V') => out.push_str(&self.version_string()),
                Some('E') => out.push('\u{1b}'),
                Some('H') => out.push_str("\u{8} \u{8}"),
                // The remote name of a network drive; local drives have none.
                Some('M') => {}
                Some('A') => out.push('&'),
                Some('C') => out.push('('),
                Some('F') => out.push(')'),
                Some('+') => out.push_str(&"+".repeat(self.dir_stack.len())),
                _ if dos => {}
                _ => break,
            }
        }
        out
    }

    // ------------------------------------------------------------------ SETLOCAL

    pub(crate) fn setlocal(&mut self) -> bool {
        let Some(frame) = self.frames.last() else { return false };
        if self.locals.len() - frame.locals_base >= 32 {
            return false;
        }
        self.locals.push(LocalState {
            env: self.env.clone(),
            delayed: self.delayed,
            extensions: self.extensions,
            cwd: self.cwd.clone(),
            drive_cwds: self.drive_cwds.clone(),
        });
        true
    }

    pub(crate) fn endlocal(&mut self) {
        let base = self.frames.last().map(|f| f.locals_base).unwrap_or(0);
        if self.locals.len() <= base {
            return;
        }
        let s = self.locals.pop().expect("local");
        self.env = s.env;
        self.delayed = s.delayed;
        self.extensions = s.extensions;
        self.cwd = s.cwd;
        self.drive_cwds = s.drive_cwds;
    }

    pub(crate) fn shift(&mut self, from: usize) {
        if let Some(frame) = self.frames.last_mut() {
            if from < frame.args.len() {
                frame.args.remove(from);
            }
            if from == 0 {
                frame.arg0_is_script = false;
            }
        }
    }

    pub(crate) fn current_script(&self) -> Option<(Rc<Script>, usize)> {
        self.frames.last().map(|f| (f.script.clone(), f.pos))
    }

    // ------------------------------------------------------------------ execution

    /// The FOR variables phase 4 substitutes: a called frame sees its caller's only inside a FOR
    /// body of its own (spec §5.1).
    pub(crate) fn active_for_vars(&self) -> &[(char, String)] {
        match self.frames.last() {
            Some(frame) if self.for_vars.len() == frame.for_base => &self.for_vars[frame.for_base..],
            _ => &self.for_vars,
        }
    }

    pub(crate) fn late_expand(&self, text: &str) -> String {
        let t = expand::for_vars(text, self.active_for_vars(), self);
        if self.delayed { expand::delayed(&t, self) } else { t }
    }

    /// Executes a node.
    pub fn exec(&mut self, node: &Node, io: &Io) -> Flow {
        if self.broken_pipe.is_some() {
            return Flow::Abort;
        }
        if self.host.take_interrupt() && (!self.in_batch() || self.ask_terminate()) {
            return Flow::Abort;
        }
        match node {
            Node::Empty | Node::Rem(_) => Flow::Next,
            Node::Simple(s) => self.exec_simple(s, io),
            Node::Block { body, redirs } => {
                let Some(io) = self.apply_redirs(redirs, io) else { return Flow::Next };
                for n in body {
                    let f = self.exec(n, &io);
                    if !matches!(f, Flow::Next) {
                        return f;
                    }
                }
                Flow::Next
            }
            Node::If(i) => self.exec_if(i, io),
            Node::For(f) => self.exec_for(f, io),
            Node::Pipe(a, b) => self.exec_pipe(a, b, io),
            Node::And(a, b) => match self.exec(a, io) {
                Flow::Next if self.last_code == 0 => self.exec(b, io),
                f => f,
            },
            Node::Or(a, b) => match self.exec(a, io) {
                Flow::Next if self.last_code != 0 => self.exec(b, io),
                f => f,
            },
            Node::Seq(a, b) => match self.exec(a, io) {
                Flow::Next => self.exec(b, io),
                f => f,
            },
        }
    }

    fn exec_simple(&mut self, s: &Simple, io: &Io) -> Flow {
        let text = self.late_expand(&s.text);
        let Some(io) = self.apply_redirs(&s.redirs, io) else { return Flow::Next };
        let ext = self.extensions;
        let (name, rest) = parse::split_command(&text, |n| crate::builtins::is_builtin(n, ext));
        if name.is_empty() {
            self.last_code = 0;
            return Flow::Next;
        }
        self.run_command(name, rest, &io, false)
    }

    /// Runs a command by name: a built-in, a batch file, an applet or a program.
    pub(crate) fn run_command(&mut self, name: &str, rest: &str, io: &Io, via_call: bool) -> Flow {
        if let Some(flow) = self.builtin(&name.to_uppercase(), rest, io) {
            return flow;
        }
        self.external(name, rest, io, via_call)
    }

    /// `a | b`. Each side runs as a child cmd would: whatever it changes in the environment or the
    /// current directory is gone afterwards. A side that is a program runs concurrently with the
    /// other, joined by an OS pipe; two internal sides run one after the other (SPEC §5.2).
    fn exec_pipe(&mut self, a: &Node, b: &Node, io: &Io) -> Flow {
        self.pipe_depth += 1;
        let flow = self.exec_pipe_sides(a, b, io);
        self.pipe_depth -= 1;
        // cmd.exe runs a pipe's stages in child cmd.exe processes; an unknown command among them
        // ends the batch file with 255 (recorded from cmd.exe).
        if self.pipe_depth == 0 && std::mem::take(&mut self.pipe_unknown) && self.in_batch() {
            self.errorlevel = 255;
            self.last_code = 255;
            return Flow::Abort;
        }
        flow
    }

    fn exec_pipe_sides(&mut self, a: &Node, b: &Node, io: &Io) -> Flow {
        // An internal left side runs in a child interpreter, as cmd.exe runs it in a child cmd.exe,
        // whatever the right side is (spec §5.2). COMMAND.COM ran the sides one after the other. An
        // unknown command stays here, where it can end the batch file with 255.
        let left_is_program = self.runs_concurrently(a);
        if self.dialect == Dialect::Cmd && !left_is_program && !self.names_unknown_command(a) {
            if let Some(me) = self.host.this_interpreter() {
                if let Some((reader, writer)) = self.host.pipe() {
                    return self.exec_pipe_child(a, b, io, &me, reader, writer);
                }
            }
        }
        let right_runs_alone = self.runs_concurrently(b);
        let left_runs_alone = !right_runs_alone && left_is_program;
        if right_runs_alone || left_runs_alone {
            if let Some((reader, writer)) = self.host.pipe() {
                return self.exec_pipe_streaming(a, b, io, reader, writer, right_runs_alone);
            }
        }
        let buffer = Rc::new(RefCell::new(Vec::new()));
        let left = Io { stdout: Sink::Buffer(buffer.clone()), ..io.clone() };
        self.run_side(a, &left);
        let data = std::mem::take(&mut *buffer.borrow_mut());
        let right = Io { stdin: Source::Bytes(Rc::new(RefCell::new(Cursor::new(data)))), ..io.clone() };
        self.run_side(b, &right);
        Flow::Next
    }

    fn exec_pipe_streaming(
        &mut self,
        a: &Node,
        b: &Node,
        io: &Io,
        reader: Source,
        writer: Sink,
        right_first: bool,
    ) -> Flow {
        // Inside a pipe that is itself running in the background, its children join that list.
        let children = io.background.clone().unwrap_or_default();
        let concurrent = Some(children.clone());
        let right_child;
        if right_first {
            // The right side is a program: start it, then let the left side write into it.
            let first = children.borrow().len();
            self.run_side(b, &Io { stdin: reader, background: concurrent.clone(), ..io.clone() });
            right_child = children.borrow().get(first).copied();
            self.run_side(a, &Io { stdout: writer, background: concurrent, ..io.clone() });
        } else {
            // Only the left side is a program: start it, then read its output as it comes.
            self.run_side(a, &Io { stdout: writer, background: concurrent, ..io.clone() });
            right_child = None;
            self.run_side(b, &Io { stdin: reader, background: None, ..io.clone() });
        }
        // Every copy of the writing end is gone with the sides' Io; the reader saw its end.
        if io.background.is_none() {
            let ids = std::mem::take(&mut *children.borrow_mut());
            for id in ids {
                let code = self.host.wait_child(id);
                if Some(id) == right_child {
                    self.errorlevel = code;
                    self.last_code = code;
                }
            }
        }
        Flow::Next
    }

    /// The command line a child interpreter gets for an internal pipe side: the side re-rendered
    /// from its tree with the active FOR variables filled in (phase 4), after the switches that
    /// carry delayed expansion and extensions over (spec §5.2).
    pub(crate) fn pipe_side_command_line(&self, node: &Node) -> String {
        // A simple command passes through phase 5 here; a block, IF or FOR reaches the child with
        // its `!var!` untouched, and the child runs with delayed expansion off.
        let rendered = crate::render::render_pipe_side(node);
        let text = match node {
            Node::Simple(_) => self.late_expand(&rendered),
            _ => expand::for_vars(&rendered, self.active_for_vars(), self),
        };
        let mut line = String::from(" /d");
        if !self.extensions {
            line.push_str(" /e:off");
        }
        line.push_str(" /c ");
        line.push_str(&text);
        line
    }

    /// Starts the left side in a child interpreter writing into the pipe, runs the right side
    /// (a program or anything internal) here reading from it, then waits for the child.
    fn exec_pipe_child(&mut self, a: &Node, b: &Node, io: &Io, me: &str, reader: Source, writer: Sink) -> Flow {
        let children = io.background.clone().unwrap_or_default();
        let first = children.borrow().len();
        {
            // The writing end must be gone from this process once the child has it, or the right
            // side would never see the end of its input.
            let left = Io { stdout: writer, background: Some(children.clone()), ..io.clone() };
            let line = self.pipe_side_command_line(a);
            let (errorlevel, last_code) = (self.errorlevel, self.last_code);
            self.spawn(me, &line, &left, true);
            (self.errorlevel, self.last_code) = (errorlevel, last_code);
        }
        self.run_side(b, &Io { stdin: reader, background: None, ..io.clone() });
        if io.background.is_none() {
            let ids: Vec<ChildId> = children.borrow_mut().drain(first..).collect();
            for id in ids {
                self.host.wait_child(id);
            }
        }
        Flow::Next
    }

    /// True when `node` is a simple command that names nothing: no internal command, applet,
    /// program or drive.
    fn names_unknown_command(&self, node: &Node) -> bool {
        let Node::Simple(s) = node else { return false };
        let text = self.late_expand(&s.text);
        let ext = self.extensions;
        let (name, _) = parse::split_command(&text, |n| crate::builtins::is_builtin(n, ext));
        if name.is_empty() || crate::builtins::is_builtin(name, ext) {
            return false;
        }
        let bare = strip_quotes(name).to_string();
        if bare.len() == 2 && bare.ends_with(':') {
            return false;
        }
        crate::applets::lookup::<H>(&bare, self.dialect).is_none() && self.resolve(&bare).is_none()
    }

    /// Runs one side of a pipe in its own scope. A side whose reader went away stops there; the
    /// stop ends with the side that was writing into that pipe, not with an inner one.
    fn run_side(&mut self, node: &Node, io: &Io) {
        let saved = self.snapshot();
        let flow = self.exec(node, io);
        self.restore(saved);
        if let Flow::Exit(_) | Flow::Abort = flow {
            self.last_code = self.errorlevel;
        }
        if let Sink::File(f) = &io.stdout {
            if self.broken_pipe == Some(sink_id(f)) {
                self.broken_pipe = None;
            }
        }
    }

    /// True once this side's output has nowhere to go: a filter stops reading.
    pub(crate) fn output_closed(&self) -> bool {
        self.broken_pipe.is_some()
    }

    /// True for a pipe stage that can run while the rest of the pipe runs: a program, or a pipe
    /// of programs. Built-ins, applets, batch files and blocks run inside this interpreter.
    fn runs_concurrently(&self, node: &Node) -> bool {
        match node {
            Node::Simple(s) => self.is_program(s),
            Node::Pipe(a, b) => self.runs_concurrently(a) && self.runs_concurrently(b),
            _ => false,
        }
    }

    /// True when a simple command resolves to a program rather than to anything run internally.
    fn is_program(&self, s: &Simple) -> bool {
        let text = self.late_expand(&s.text);
        let ext = self.extensions;
        let (name, _) = parse::split_command(&text, |n| crate::builtins::is_builtin(n, ext));
        if name.is_empty() || crate::builtins::is_builtin(name, ext) {
            return false;
        }
        let bare = strip_quotes(name).to_string();
        if bare.len() == 2 && bare.ends_with(':') {
            return false;
        }
        let found = self.resolve(&bare);
        let ext = |p: &str| winpath::split_ext(winpath::file_name(p)).1.to_ascii_lowercase();
        match found {
            None => false,
            // Under COMMAND the applet runs whatever PATH holds (see `external`).
            Some(_)
                if self.dialect == Dialect::Command && crate::applets::lookup::<H>(&bare, self.dialect).is_some() =>
            {
                false
            }
            Some(p) if crate::applets::lookup::<H>(&bare, self.dialect).is_some() => {
                [".exe", ".com"].contains(&ext(&p).as_str())
            }
            Some(p) => ![".bat", ".cmd"].contains(&ext(&p).as_str()),
        }
    }

    fn snapshot(&self) -> LocalState {
        LocalState {
            env: self.env.clone(),
            delayed: self.delayed,
            extensions: self.extensions,
            cwd: self.cwd.clone(),
            drive_cwds: self.drive_cwds.clone(),
        }
    }

    fn restore(&mut self, s: LocalState) {
        self.env = s.env;
        self.delayed = s.delayed;
        self.extensions = s.extensions;
        self.cwd = s.cwd;
        self.drive_cwds = s.drive_cwds;
    }

    /// Applies redirections; `None` (after reporting) when a target cannot be opened.
    fn apply_redirs(&mut self, redirs: &[Redir], io: &Io) -> Option<Io> {
        let mut io = io.clone();
        for r in redirs {
            match &r.kind {
                RedirKind::Out { target, append } => {
                    let t = strip_quotes(&self.late_expand(target)).to_string();
                    let sink = match t.to_uppercase().as_str() {
                        "NUL" => Sink::Null,
                        // The terminal, which stays the screen while stdout is redirected.
                        "CON" => match self.host.open_terminal() {
                            Some(f) => Sink::File(Rc::new(RefCell::new(f))),
                            None => Sink::Console,
                        },
                        _ => {
                            let path = self.abs(&t);
                            match self.host.create_file(&path, *append) {
                                Ok(f) => Sink::File(Rc::new(RefCell::new(f))),
                                Err(_) => {
                                    let msg = if self.host.metadata(&path).is_some_and(|m| m.is_dir) {
                                        "Access is denied."
                                    } else {
                                        "The system cannot find the path specified."
                                    };
                                    self.errln(&io, msg);
                                    self.last_code = 1;
                                    self.errorlevel = 1;
                                    return None;
                                }
                            }
                        }
                    };
                    match r.fd {
                        1 => io.stdout = sink,
                        2 => io.stderr = sink,
                        _ => {}
                    }
                }
                RedirKind::In(target) => {
                    let t = strip_quotes(&self.late_expand(target)).to_string();
                    if t.eq_ignore_ascii_case("NUL") {
                        io.stdin = Source::Null;
                    } else {
                        let path = self.resolve_for_reading(&t);
                        if self.host.metadata(&path).is_none_or(|m| m.is_dir) {
                            self.errln(&io, "The system cannot find the file specified.");
                            self.last_code = 1;
                            self.errorlevel = 1;
                            return None;
                        }
                        io.stdin = Source::File(path);
                    }
                }
                RedirKind::Dup(from) => {
                    let sink = match from {
                        1 => io.stdout.clone(),
                        2 => io.stderr.clone(),
                        _ => continue,
                    };
                    match r.fd {
                        1 => io.stdout = sink,
                        2 => io.stderr = sink,
                        _ => {}
                    }
                }
            }
        }
        Some(io)
    }

    fn exec_if(&mut self, node: &IfNode, io: &Io) -> Flow {
        let truth = match &node.cond {
            Cond::Exist(p) => {
                let raw = self.late_expand(p);
                let p = strip_quotes(&raw).to_string();
                // `dir\NUL` works as "the directory exists" only unquoted (recorded from cmd.exe).
                if raw.contains('"') && winpath::file_name(&p).eq_ignore_ascii_case("nul") && p.contains(['\\', '/']) {
                    false
                } else if self.dialect == Dialect::Command
                    && !winpath::file_name(&p).eq_ignore_ascii_case("nul")
                    && self.host.metadata(&self.abs(&p)).is_some_and(|m| m.is_dir)
                {
                    // COMMAND.COM looks for files: a directory does not exist for IF EXIST.
                    false
                } else {
                    self.exists(&p)
                }
            }
            Cond::Defined(v) => {
                let v = self.late_expand(v);
                self.lookup(&v).is_some()
            }
            Cond::ErrorLevel(n) => match parse_int(&self.late_expand(n)) {
                Some(n) => self.errorlevel as i64 >= n,
                None => {
                    self.errln(io, "The syntax of the command is incorrect.");
                    return Flow::Abort;
                }
            },
            Cond::CmdExtVersion(n) => parse_int(&self.late_expand(n)).is_some_and(|n| self.extensions && n <= 2),
            Cond::Compare { lhs, op, rhs } => {
                let l = self.late_expand(lhs);
                let r = self.late_expand(rhs);
                compare(&l, *op, &r, node.ignore_case)
            }
        };
        if truth != node.negate {
            self.exec(&node.then, io)
        } else if let Some(other) = &node.otherwise {
            self.exec(other, io)
        } else {
            Flow::Next
        }
    }

    /// `IF EXIST`: wildcards match any entry, and `dir\NUL` means "the directory exists".
    pub(crate) fn exists(&self, p: &str) -> bool {
        if p.is_empty() {
            return false;
        }
        let full = self.abs(p);
        let name = winpath::file_name(&full);
        if !p.contains(['\\', '/', ':']) && is_device(name) {
            return true;
        }
        if name.eq_ignore_ascii_case("nul") {
            return self.host.metadata(&winpath::parent(&full)).is_some_and(|m| m.is_dir);
        }
        if winpath::has_wildcard(name) {
            return self
                .host
                .read_dir(&winpath::parent(&full))
                .map(|entries| entries.iter().any(|e| winpath::wildcard_match(name, &e.name)))
                .unwrap_or(false);
        }
        self.host.metadata(&full).is_some()
    }

    fn exec_for(&mut self, node: &ForNode, io: &Io) -> Flow {
        let set = self.late_expand(&node.set);
        let values: Vec<Vec<String>> = match node.kind {
            ForKind::Files | ForKind::Dirs => self.for_files(&set, node.kind == ForKind::Dirs),
            ForKind::Recursive => {
                let root = strip_quotes(&self.late_expand(&node.options)).to_string();
                self.for_recursive(&root, &set)
            }
            ForKind::Numeric => return self.for_numeric(node, &set, io),
            ForKind::Lines => {
                let options = self.late_expand(&node.options);
                match self.for_lines(&options, &set, io) {
                    Some(v) => v,
                    None => return Flow::Next,
                }
            }
        };
        for row in values {
            let pushed = row.len();
            for (k, v) in row.into_iter().enumerate() {
                self.for_vars.push((offset_var(node.var, k), v));
            }
            self.echo_for_body(&node.body);
            let f = self.exec(&node.body, io);
            self.for_vars.truncate(self.for_vars.len() - pushed);
            if !matches!(f, Flow::Next) {
                return f;
            }
        }
        Flow::Next
    }

    fn for_numeric(&mut self, node: &ForNode, set: &str, io: &Io) -> Flow {
        let nums: Vec<i64> =
            set.split(|c: char| is_delim(c)).filter(|s| !s.is_empty()).map(|s| parse_int(s).unwrap_or(0)).collect();
        let (start, step, end) =
            (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
        let mut i = start;
        while (step >= 0 && i <= end) || (step < 0 && i >= end) {
            self.for_vars.push((node.var, i.to_string()));
            self.echo_for_body(&node.body);
            let f = self.exec(&node.body, io);
            self.for_vars.pop();
            if !matches!(f, Flow::Next) {
                return f;
            }
            i += step;
        }
        Flow::Next
    }

    fn for_files(&mut self, set: &str, dirs: bool) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        // COMMAND.COM splits the set at every delimiter; quotes do not group (`"q w"` is `"q`, `w"`).
        let tokens: Vec<String> = if self.dialect == Dialect::Command {
            set.split(is_delim).filter(|t| !t.is_empty()).map(str::to_string).collect()
        } else {
            split_batch_args(set)
        };
        for token in tokens {
            let bare = strip_quotes(&token).to_string();
            let name = winpath::file_name(&bare).to_string();
            if winpath::has_wildcard(&name) {
                let prefix = &bare[..bare.len() - name.len()];
                for entry in self.matching(&self.abs(if prefix.is_empty() { "." } else { prefix }), &name, Some(dirs)) {
                    out.push(vec![format!("{prefix}{entry}")]);
                }
            } else {
                out.push(vec![token]);
            }
        }
        out
    }

    fn for_recursive(&mut self, root: &str, set: &str) -> Vec<Vec<String>> {
        let root = if root.is_empty() { self.cwd.clone() } else { self.abs(root) };
        let mut dirs = vec![root];
        let mut i = 0;
        while i < dirs.len() {
            let subs: Vec<String> =
                self.matching(&dirs[i], "*", Some(true)).into_iter().map(|d| winpath::join(&dirs[i], &d)).collect();
            dirs.splice(i + 1..i + 1, subs);
            i += 1;
        }
        let mut out = Vec::new();
        for dir in &dirs {
            for token in split_batch_args(set) {
                let bare = strip_quotes(&token);
                if winpath::has_wildcard(&bare) {
                    for f in self.matching(dir, &bare, Some(false)) {
                        out.push(vec![winpath::join(dir, &f)]);
                    }
                } else {
                    out.push(vec![winpath::join(dir, &bare)]);
                }
            }
        }
        out
    }

    /// Names in `dir` matching `pattern`, sorted case-insensitively; `dirs` picks directories
    /// (`Some(true)`), files (`Some(false)`) or both. Hidden entries are skipped.
    pub(crate) fn matching(&self, dir: &str, pattern: &str, dirs: Option<bool>) -> Vec<String> {
        let mut names: Vec<String> = self
            .host
            .read_dir(dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| dirs.is_none_or(|d| e.info.is_dir == d) && !e.info.hidden)
            .filter(|e| winpath::wildcard_match(pattern, &e.name))
            .map(|e| e.name)
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    fn for_lines(&mut self, options: &str, set: &str, io: &Io) -> Option<Vec<Vec<String>>> {
        let opts = ForFOptions::parse(options)?;
        let set = set.trim();
        let (string_q, command_q) = if opts.usebackq { ('\'', '`') } else { ('"', '\'') };
        let mut text = String::new();
        if set.starts_with(string_q) && set.len() >= 2 && set.ends_with(string_q) {
            text = set[1..set.len() - 1].to_string();
        } else if set.starts_with(command_q) && set.len() >= 2 && set.ends_with(command_q) {
            text = self.capture(&set[1..set.len() - 1], io);
        } else {
            for file in split_batch_args(set) {
                let path = self.resolve_for_reading(&strip_quotes(&file));
                match self.host.read_file(&path) {
                    Ok(bytes) => text.push_str(&self.decode_file(&bytes)),
                    Err(_) => {
                        self.errln(io, &format!("The system cannot find the file {}.", strip_quotes(&file)));
                        self.errorlevel = 1;
                        return None;
                    }
                }
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
        }
        let mut rows = Vec::new();
        for line in text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).skip(opts.skip) {
            if line.is_empty() || opts.eol.is_some_and(|e| line.starts_with(e)) {
                continue;
            }
            if let Some(row) = opts.tokenize(line) {
                rows.push(row);
            }
        }
        Some(rows)
    }

    /// Runs a command line as `cmd /c` would and returns what it wrote to stdout.
    pub(crate) fn capture(&mut self, command: &str, io: &Io) -> String {
        let buffer = Rc::new(RefCell::new(Vec::new()));
        let child = Io { stdout: Sink::Buffer(buffer.clone()), ..io.clone() };
        let saved = self.snapshot();
        let saved_for = std::mem::take(&mut self.for_vars);
        let expanded = expand::percent(command, false, self);
        match parse::parse_line(&expanded) {
            Ok(line) => {
                self.exec(&line.node, &child);
            }
            Err(e) => self.errln(io, &e.to_string()),
        }
        self.for_vars = saved_for;
        self.restore(saved);
        let data = buffer.borrow();
        decode(&data)
    }

    // ------------------------------------------------------------------ external programs

    fn external(&mut self, name: &str, rest: &str, io: &Io, via_call: bool) -> Flow {
        let bare = strip_quotes(name).to_string();
        if bare.len() == 2 && bare.ends_with(':') && bare.as_bytes()[0].is_ascii_alphabetic() && rest.trim().is_empty()
        {
            return self.change_drive(bare.as_bytes()[0] as char, io);
        }
        let found = self.resolve_command(&bare);
        let windows_ext = |p: &str| {
            let ext = winpath::split_ext(winpath::file_name(p)).1.to_ascii_lowercase();
            [".exe", ".com", ".bat", ".cmd"].contains(&ext.as_str())
        };
        // `C:\DOS\SMARTDRV.EXE`, `%SystemRoot%\System32\xcopy.exe`: a tool named by a path that
        // does not exist is the applet of that name.
        let applet = crate::applets::lookup(&bare, self.dialect).or_else(|| {
            let named_by_path = bare.contains(['\\', '/', ':']);
            (found.is_none() && named_by_path)
                .then(|| crate::applets::lookup(winpath::file_name(&bare), self.dialect))
                .flatten()
        });
        if let Some(applet) = applet {
            // Under COMMAND the DOS tool wins over a Windows one of the same name (CHOICE /T:c,nn).
            if self.dialect == Dialect::Command || !found.as_deref().is_some_and(windows_ext) {
                let name = winpath::file_name(&bare).to_string();
                if crate::help::asks_for_help(rest) && !name.to_ascii_uppercase().starts_with("SMARTDRV") {
                    // A tool's usage sets ERRORLEVEL 0; a built-in's leaves it alone.
                    let flow = self.show_help(&name, io);
                    self.errorlevel = self.last_code;
                    return flow;
                }
                return applet(self, rest, io);
            }
        }
        let Some(path) = found else {
            if self.dialect == Dialect::Command {
                self.errln(io, "Bad command or file name");
                return Flow::Next;
            }
            if self.pipe_depth > 0 {
                self.pipe_unknown = true;
            }
            if self.frames.is_empty() {
                self.top_code = Some(1);
            }
            self.errln(io, &format!("'{bare}' is not recognized as an internal or external command,"));
            self.errln(io, "operable program or batch file.");
            self.errorlevel = 9009;
            self.last_code = 9009;
            return Flow::Next;
        };
        let ext = winpath::split_ext(winpath::file_name(&path)).1.to_ascii_lowercase();
        if ext == ".bat" || ext == ".cmd" {
            let Some(script) = self.load_script(&path) else {
                self.errln(io, "The system cannot find the file specified.");
                return Flow::Next;
            };
            if via_call || !self.in_batch() {
                return self.call_batch(script, 0, name, rest, io);
            }
            return Flow::Chain { script, arg0: name.to_string(), args: rest.to_string(), io: io.clone() };
        }
        // A document runs through the open command of its association (spec §6, ASSOC/FTYPE).
        if !self.runnable_ext(&ext)
            && !self.host.metadata(&path).is_some_and(|m| m.executable)
            && let Some(command) = self.open_command(&ext)
        {
            let line = open_command_line(&command, &path, rest);
            let ext_on = self.extensions;
            let (program, args) = crate::parse::split_command(&line, |n| crate::builtins::is_builtin(n, ext_on));
            let (program, args) = (strip_quotes(program).into_owned(), args.to_string());
            return self.run_command(&program, &args, io, via_call);
        }
        self.spawn(&path, rest, io, true)
    }

    /// Finds a program as a command line names it: [`resolve`](Self::resolve), and `cmd` or
    /// `command`, always there on Windows, is this interpreter (COMSPEC) when PATH has none.
    pub(crate) fn resolve_command(&self, name: &str) -> Option<String> {
        self.resolve(name).or_else(|| {
            let stem = winpath::split_ext(name).0.to_ascii_lowercase();
            (stem == "cmd" || stem == "command").then(|| self.lookup("COMSPEC")).flatten()
        })
    }

    pub(crate) fn spawn(&mut self, path: &str, rest: &str, io: &Io, wait: bool) -> Flow {
        let cwd = self.cwd.clone();
        self.spawn_in(path, rest, io, wait, &cwd, None)
    }

    /// Starts a program in the folder `cwd`, in a window of its own with the given title if
    /// `window` is set (`START`).
    pub(crate) fn spawn_in(
        &mut self,
        path: &str,
        rest: &str,
        io: &Io,
        wait: bool,
        cwd: &str,
        window: Option<String>,
    ) -> Flow {
        let (args, quoted) = split_program_args_quoted(rest).into_iter().unzip();
        let request = SpawnRequest {
            program: path.to_string(),
            args,
            quoted,
            raw_args: rest.to_string(),
            cwd: cwd.to_string(),
            env: self.env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            stdin: io.stdin.clone(),
            stdout: io.stdout.clone(),
            stderr: io.stderr.clone(),
            wait,
            window,
        };
        if let (Some(children), true) = (&io.background, wait) {
            match self.host.spawn_background(request) {
                Ok(id) => {
                    children.borrow_mut().push(id);
                    self.errorlevel = 0;
                    self.last_code = 0;
                }
                Err(e) => self.spawn_failed(path, &e, io),
            }
            return Flow::Next;
        }
        match self.host.spawn(request) {
            Ok(code) => {
                self.errorlevel = code;
                self.last_code = code;
            }
            Err(e) => self.spawn_failed(path, &e, io),
        }
        Flow::Next
    }

    /// Reports a program that could not be started in cmd.exe's words, never with the host's
    /// error number (spec §5.4).
    fn spawn_failed(&mut self, path: &str, e: &std::io::Error, io: &Io) {
        let name = winpath::file_name(path).to_string();
        // cmd.exe's ERRORLEVEL after a failed start is the Windows error code.
        let code = match e.kind() {
            std::io::ErrorKind::PermissionDenied => {
                self.errln(io, "Access is denied.");
                5
            }
            std::io::ErrorKind::NotFound => {
                self.errln(io, &format!("'{name}' is not recognized as an internal or external command,"));
                self.errln(io, "operable program or batch file.");
                9009
            }
            // A message of our own (a Windows program with no CMD_EXE_RUNNER) says what to do.
            _ if e.raw_os_error().is_none() => {
                self.errln(io, &format!("{name}: {e}"));
                9009
            }
            // Not a program this machine runs: Windows' ERROR_EXE_MACHINE_TYPE_MISMATCH.
            _ => {
                self.errln(
                    io,
                    &format!(
                        "This version of {path} is not compatible with the version of Windows you're running. Check your computer's system information and then contact the software publisher."
                    ),
                );
                216
            }
        };
        self.errorlevel = code;
        self.last_code = code;
    }

    /// Finds a program: the current directory, then each PATH entry; PATHEXT extensions first,
    /// then a native executable without extension, then `name` for a `name.exe` that is missing.
    pub(crate) fn resolve(&self, name: &str) -> Option<String> {
        let pathext: Vec<String> = self
            .env
            .get("PATHEXT")
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_string)
            .collect();
        let try_base = |base: &str| -> Option<String> {
            let ext = winpath::split_ext(winpath::file_name(base)).1;
            let is_file = |p: &str| self.host.metadata(p).filter(|m| !m.is_dir);
            if !ext.is_empty() && is_file(base).is_some() {
                return Some(base.to_string());
            }
            for e in &pathext {
                let candidate = format!("{base}{e}");
                if is_file(&candidate).is_some() {
                    return self.host.canonicalize(&candidate).or(Some(candidate));
                }
            }
            if ext.is_empty() && is_file(base).is_some_and(|m| m.executable) {
                return Some(base.to_string());
            }
            let lower = ext.to_ascii_lowercase();
            if lower == ".exe" || lower == ".com" {
                let stem = &base[..base.len() - ext.len()];
                if is_file(stem).is_some_and(|m| m.executable) {
                    return Some(stem.to_string());
                }
            }
            None
        };
        if name.contains(['\\', '/', ':']) {
            return try_base(&self.abs(name));
        }
        if let Some(found) = try_base(&winpath::join(&self.cwd, name)) {
            return Some(found);
        }
        // APPEND /X:ON hooks the search of the current folder, so its data path comes before PATH.
        if let Some(found) = self
            .residents
            .append
            .as_ref()
            .filter(|a| a.extended)
            .and_then(|a| a.folders().into_iter().find_map(|d| try_base(&winpath::join(&self.abs(d), name))))
        {
            return Some(found);
        }
        let path = self.env.get("PATH").unwrap_or("").to_string();
        path.split(';')
            .map(|d| strip_quotes(d.trim()))
            .filter(|d| !d.is_empty())
            .find_map(|d| try_base(&winpath::join(&d, name)))
    }

    fn change_drive(&mut self, drive: char, io: &Io) -> Flow {
        let drive = drive.to_ascii_uppercase();
        if !self.drive_usable(drive, io) {
            return Flow::Next;
        }
        let target = self.cwd_of(drive);
        let target = if self.host.metadata(&target).is_some_and(|m| m.is_dir) { target } else { format!("{drive}:\\") };
        self.set_cwd(&target);
        self.last_code = 0;
        Flow::Next
    }

    /// Whether a drive can be used now. When not, says why in the dialect's words and sets
    /// ERRORLEVEL 1: cmd's *The system cannot find the drive specified.* and *The device is not
    /// ready.*, COMMAND.COM's *Invalid drive specification* and its critical-error prompt, which
    /// retries on `R` and gives up on `A`, `F` or the end of input.
    pub(crate) fn drive_usable(&mut self, drive: char, io: &Io) -> bool {
        let fail = |me: &mut Self| {
            me.last_code = 1;
            me.errorlevel = 1;
            false
        };
        loop {
            match (self.host.drive_state(drive), self.dialect) {
                (DriveState::Ready, _) => return true,
                (DriveState::Missing, Dialect::Cmd) => {
                    self.errln(io, "The system cannot find the drive specified.");
                    return fail(self);
                }
                (DriveState::Missing, Dialect::Command) => {
                    self.errln(io, "Invalid drive specification");
                    return fail(self);
                }
                (DriveState::NotReady, Dialect::Cmd) => {
                    self.errln(io, "The device is not ready.");
                    return fail(self);
                }
                (DriveState::NotReady, Dialect::Command) => {
                    let letter = drive.to_ascii_uppercase();
                    self.errln(io, "");
                    self.errln(io, &format!("Not ready reading drive {letter}"));
                    let nl = self.host.newline();
                    self.host.console_write(true, b"Abort, Retry, Fail?");
                    let key = self.host.console_read_key(None);
                    let answer = match key {
                        Key::Pressed(c) => c.to_ascii_uppercase(),
                        Key::TimedOut | Key::End => 'F',
                    };
                    self.host.console_write(true, format!("{answer}{nl}").as_bytes());
                    if answer == 'A' || answer == 'F' {
                        return fail(self);
                    }
                    // `R` retries; any other key asks again.
                }
            }
        }
    }

    // ------------------------------------------------------------------ paths and variables

    pub(crate) fn cwd_of(&self, drive: char) -> String {
        if Some(drive) == winpath::drive_of(&self.cwd) {
            self.cwd.clone()
        } else {
            self.drive_cwds.get(&drive).cloned().unwrap_or_else(|| format!("{drive}:\\"))
        }
    }

    /// Makes `target` the current directory; the old drive remembers where it was.
    pub(crate) fn set_cwd(&mut self, target: &str) {
        if let Some(old) = winpath::drive_of(&self.cwd) {
            self.drive_cwds.insert(old, self.cwd.clone());
        }
        self.cwd = target.to_string();
    }

    /// The file a program opening `name` for reading gets: `name` itself when it exists, else, while
    /// APPEND has a data path (COMMAND), the first of its folders that holds the name (spec §6,
    /// `APPEND`); `name` again when none does. `/PATH:OFF` leaves names with a drive or folder alone,
    /// and a name whose folder does not exist stays as it is: MS-DOS answers *path not found*, which
    /// APPEND does not retry (recorded). Writes never come here.
    pub(crate) fn resolve_for_reading(&self, name: &str) -> String {
        let full = self.abs(name);
        let Some(append) = &self.residents.append else { return full };
        let file = winpath::file_name(name);
        if append.path.is_none()
            || file.is_empty()
            || winpath::has_wildcard(file)
            || self.host.metadata(&full).is_some()
            || (name.contains(['\\', '/', ':'])
                && (!append.with_paths || self.host.metadata(&winpath::parent(&full)).is_none_or(|m| !m.is_dir)))
        {
            return full;
        }
        append
            .folders()
            .into_iter()
            .map(|dir| winpath::join(&self.abs(dir), file))
            .find(|candidate| self.host.metadata(candidate).is_some_and(|m| !m.is_dir))
            .unwrap_or(full)
    }

    /// The file a program finding `name` with find-first gets (COPY's sources, FC's first file):
    /// APPEND answers find-first only with `/X:ON` (recorded from MS-DOS 6.22), otherwise `name`.
    pub(crate) fn resolve_for_finding(&self, name: &str) -> String {
        match &self.residents.append {
            Some(append) if append.extended => self.resolve_for_reading(name),
            _ => self.abs(name),
        }
    }

    /// Resolves a path against the current directories.
    pub fn abs(&self, path: &str) -> String {
        winpath::absolutize(&self.cwd, |d| self.cwd_of(d), path)
    }

    /// A variable, environment first, then the dynamic ones (`%CD%`, `%RANDOM%`, …), which
    /// COMMAND.COM does not have (`%ERRORLEVEL%` is empty there, recorded from MS-DOS 6.22).
    pub fn lookup(&self, name: &str) -> Option<String> {
        if let Some(v) = self.env.get(name) {
            return Some(v.to_string());
        }
        if self.dialect == Dialect::Command {
            return None;
        }
        Some(match name.to_uppercase().as_str() {
            "CD" => self.cwd.clone(),
            "__CD__" => winpath::join(&self.cwd, ""),
            "ERRORLEVEL" => self.errorlevel.to_string(),
            "RANDOM" => {
                let mut x = self.rng.get();
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                self.rng.set(x);
                (x % 32768).to_string()
            }
            "DATE" => self.date_string(),
            "TIME" => self.time_string(),
            "CMDEXTVERSION" if self.extensions => "2".into(),
            "CMDCMDLINE" => self.command_line.clone(),
            "HIGHESTNUMANODENUMBER" => "0".into(),
            _ => return None,
        })
    }

    /// Today as `%DATE%`, `DATE /T` and `$D` show it: `Sun 12/20/2026`, or as `CMD_DATE_FORMAT`
    /// spells it (spec §8).
    pub(crate) fn date_string(&self) -> String {
        let t = self.host.now();
        match self.env.get("CMD_DATE_FORMAT").filter(|f| !f.is_empty()) {
            Some(f) => crate::clock::format(f, &t),
            None => crate::clock::format("ddd MM/dd/yyyy", &t),
        }
    }

    /// The time as `%TIME%`, `TIME` and `$T` show it: ` 9:05:07.42`, or as `CMD_TIME_FORMAT`
    /// spells it.
    pub(crate) fn time_string(&self) -> String {
        let t = self.host.now();
        match self.env.get("CMD_TIME_FORMAT").filter(|f| !f.is_empty()) {
            Some(f) => crate::clock::format(f, &t),
            None => crate::clock::format("H:mm:ss.cc", &t),
        }
    }

    /// The code page CHCP and MODE report: the one CHCP selected, else 65001 (UTF-8, spec §3).
    pub(crate) fn active_code_page(&self) -> u32 {
        self.code_page.map_or(65001, |p| p.number())
    }

    /// A file's date as DIR and FORFILES' `@fdate` show it when `CMD_DATE_FORMAT` is set: that
    /// pattern without the weekday. `None` for the US default, which each command spells itself.
    pub(crate) fn short_date(&self, t: &crate::host::LocalTime) -> Option<String> {
        let pattern = self.env.get("CMD_DATE_FORMAT").filter(|f| !f.is_empty())?;
        let short = pattern.replace("ddd ", "").replace("ddd", "");
        Some(crate::clock::format(short.trim(), t))
    }

    /// The date order the DATE prompt names and reads: `mm-dd-yy`, or the order of the day, month
    /// and year in `CMD_DATE_FORMAT`.
    pub(crate) fn date_order(&self) -> crate::clock::DateOrder {
        crate::clock::DateOrder::of(self.env.get("CMD_DATE_FORMAT").unwrap_or("MM/dd/yyyy"))
    }

    /// What `VER` and `$V` show: the host's operating system in the shape scripts parse, cmd's
    /// `Microsoft Windows [Version 10.0.19045]` or COMMAND.COM's `MS-DOS Version 6.22`.
    pub(crate) fn version_string(&self) -> String {
        let os = self.host.os_version();
        match self.dialect {
            Dialect::Cmd => format!("{} [Version {}]", os.name, os.version),
            Dialect::Command => format!("{} Version {}", os.name, os.version),
        }
    }

    // ------------------------------------------------------------------ output

    pub(crate) fn write(&mut self, sink: &Sink, data: &[u8]) {
        match sink {
            Sink::Console => {
                self.host.console_write(false, data);
                if self.broken_pipe.is_none() && self.host.console_output_closed() {
                    self.broken_pipe = Some(CONSOLE_SINK);
                    self.errln_console("The process tried to write to a nonexistent pipe.");
                }
            }
            Sink::ConsoleErr => self.host.console_write(true, data),
            Sink::Null => {}
            Sink::File(f) => {
                let result = f.borrow_mut().write_all(data);
                if let Err(e) = result {
                    if e.kind() == std::io::ErrorKind::BrokenPipe && self.broken_pipe.is_none() {
                        self.broken_pipe = Some(sink_id(f));
                        self.errln_console("The process tried to write to a nonexistent pipe.");
                    }
                }
            }
            Sink::Buffer(b) => b.borrow_mut().extend_from_slice(data),
        }
    }

    pub(crate) fn out(&mut self, io: &Io, text: &str) {
        let bytes = self.text_bytes(&io.stdout, text);
        self.write(&io.stdout, &bytes);
    }

    pub(crate) fn outln(&mut self, io: &Io, text: &str) {
        let nl = self.host.newline();
        let line = format!("{text}{nl}");
        let bytes = self.text_bytes(&io.stdout, &line);
        self.write(&io.stdout, &bytes);
    }

    pub(crate) fn errln(&mut self, io: &Io, text: &str) {
        let nl = self.host.newline();
        let line = format!("{text}{nl}");
        let bytes = self.text_bytes(&io.stderr, &line);
        self.write(&io.stderr, &bytes);
    }

    fn errln_console(&mut self, text: &str) {
        let nl = self.host.newline();
        self.host.console_write(true, format!("{text}{nl}").as_bytes());
    }

    /// True when stdin delivers its lines as they are produced (a pipe or the console), so a
    /// filter should answer line by line rather than read everything first.
    pub(crate) fn stdin_streams(&self, io: &Io) -> bool {
        matches!(io.stdin, Source::Stream(_) | Source::Console | Source::Bytes(_))
    }

    /// Reads one line from a command's stdin.
    pub(crate) fn read_line(&mut self, io: &Io) -> Option<String> {
        match &io.stdin {
            Source::Console => self.host.console_read_line(),
            Source::Null => None,
            Source::File(path) => {
                let data = self.host.read_file(path).ok()?;
                let text = decode(&data);
                text.lines().next().map(str::to_string)
            }
            Source::Bytes(cursor) => read_one_line(&mut *cursor.borrow_mut()),
            Source::Stream(stream) => read_one_line(&mut *stream.borrow_mut()),
        }
    }

    /// Reads all of a command's stdin.
    pub(crate) fn read_all(&mut self, io: &Io) -> String {
        match &io.stdin {
            Source::File(path) => self.host.read_file(path).map(|d| decode(&d)).unwrap_or_default(),
            Source::Bytes(cursor) => {
                let mut c = cursor.borrow_mut();
                let pos = c.position() as usize;
                let text = decode(&c.get_ref()[pos.min(c.get_ref().len())..]);
                let end = c.get_ref().len() as u64;
                c.set_position(end);
                text
            }
            Source::Null => String::new(),
            Source::Stream(stream) => {
                let mut data = Vec::new();
                let _ = stream.borrow_mut().read_to_end(&mut data);
                decode(&data)
            }
            Source::Console => {
                let mut text = String::new();
                while let Some(line) = self.host.console_read_line() {
                    text.push_str(&line);
                    text.push('\n');
                }
                text
            }
        }
    }

    // ------------------------------------------------------------------ path modifiers

    fn path_modifiers(&self, mods: &str, value: &str) -> String {
        // `%~` drops one leading and one trailing quote, not the ones inside (`"a"b"` → `a"b`).
        let v = value.strip_prefix('"').unwrap_or(value);
        let mut v = v.strip_suffix('"').unwrap_or(v).to_string();
        if mods.is_empty() {
            return v;
        }
        let mut letters = mods.to_string();
        if let Some(start) = mods.find('$') {
            let end = mods[start..].find(':').map(|k| start + k).unwrap_or(mods.len());
            let var = &mods[start + 1..end];
            letters = format!("{}{}", &mods[..start], &mods[(end + 1).min(mods.len())..]);
            let dirs = self.lookup(var).unwrap_or_default();
            match dirs
                .split(';')
                .filter(|d| !d.is_empty())
                .map(|d| self.abs(&winpath::join(d, &v)))
                .find(|p| self.host.metadata(p).is_some())
            {
                Some(found) => v = found,
                None => return String::new(),
            }
            if letters.is_empty() {
                return v;
            }
        }
        if v.is_empty() {
            return v;
        }
        let mut full = self.abs(&v);
        // A path ending in a separator names a folder by its path alone: no name, no extension.
        if (v.ends_with('\\') || v.ends_with('/')) && !full.ends_with('\\') {
            full.push('\\');
        }
        let meta = self.host.metadata(&full);
        let mut parts: Vec<String> = Vec::new();
        if letters.contains('a') {
            if let Some(m) = &meta {
                let attr = format!(
                    "{}{}{}{}-----",
                    if m.is_dir { 'd' } else { '-' },
                    if m.readonly { 'r' } else { '-' },
                    if m.is_dir { '-' } else { 'a' },
                    if m.hidden { 'h' } else { '-' }
                );
                parts.push(attr);
            }
        }
        if letters.contains('t') {
            if let Some(t) = meta.as_ref().and_then(|m| m.modified) {
                let (h12, ampm) = match t.hour {
                    0 => (12, "AM"),
                    1..=11 => (t.hour, "AM"),
                    12 => (12, "PM"),
                    h => (h - 12, "PM"),
                };
                parts.push(format!("{:02}/{:02}/{:04} {:02}:{:02} {ampm}", t.month, t.day, t.year, h12, t.minute));
            }
        }
        if letters.contains('z') {
            if let Some(m) = meta.as_ref().filter(|m| !m.is_dir) {
                parts.push(m.size.to_string());
            }
        }
        let f = letters.contains('f');
        let (d, p, n, x) = (
            f || letters.contains('d'),
            f || letters.contains('p'),
            f || letters.contains('n'),
            f || letters.contains('x'),
        );
        let any_path = d || p || n || x;
        if any_path {
            let (drive, rest) = winpath::split_drive(&full);
            let name = winpath::file_name(&full);
            let (stem, ext) = winpath::split_ext(name);
            let mut s = String::new();
            if d {
                s.push_str(&format!("{}:", drive.unwrap_or('C')));
            }
            if p {
                let dir = &rest[..rest.len() - name.len()];
                s.push_str(dir);
            }
            if n {
                s.push_str(stem);
            }
            if x {
                s.push_str(ext);
            }
            parts.push(s);
        } else if !letters.chars().any(|c| "atz".contains(c)) {
            parts.push(v.clone());
        }
        parts.join(" ")
    }
}

impl<H: Host> Expander for Interpreter<H> {
    fn var(&self, name: &str) -> Option<String> {
        self.lookup(name)
    }

    fn arg(&self, n: usize) -> Option<String> {
        self.frames.last().map(|f| f.args.get(n).cloned().unwrap_or_default())
    }

    fn all_args(&self) -> String {
        self.frames.last().map(|f| f.all_args.clone()).unwrap_or_default()
    }

    fn modify_arg(&self, n: usize, mods: &str) -> String {
        let Some(frame) = self.frames.last() else { return String::new() };
        if n == 0 && frame.arg0_is_script && !mods.is_empty() && !mods.contains('$') {
            return self.path_modifiers(mods, &frame.script.path);
        }
        let value = frame.args.get(n).cloned().unwrap_or_default();
        self.path_modifiers(mods, &value)
    }

    fn modify(&self, mods: &str, value: &str) -> String {
        self.path_modifiers(mods, value)
    }

    fn extensions(&self) -> bool {
        self.extensions
    }
}

/// `/F` options: `eol= skip= delims= tokens= usebackq`.
struct ForFOptions {
    eol: Option<char>,
    skip: usize,
    delims: Vec<char>,
    tokens: Vec<usize>,
    star: bool,
    usebackq: bool,
}

impl ForFOptions {
    fn parse(text: &str) -> Option<Self> {
        let mut o =
            Self { eol: Some(';'), skip: 0, delims: vec![' ', '\t'], tokens: vec![1], star: false, usebackq: false };
        const KEYS: [&str; 5] = ["eol=", "skip=", "delims=", "tokens=", "usebackq"];
        let lower = text.to_lowercase();
        let mut i = 0;
        while i < text.len() {
            if text[i..].starts_with(' ') {
                i += 1;
                continue;
            }
            let rest = &lower[i..];
            let key = KEYS.iter().find(|k| rest.starts_with(*k))?;
            i += key.len();
            match *key {
                "usebackq" => o.usebackq = true,
                "eol=" => {
                    o.eol = text[i..].chars().next();
                    i += o.eol.map(char::len_utf8).unwrap_or(0);
                }
                "delims=" => {
                    // The value runs to the next option, so `delims= ` as the last option means space.
                    let end = KEYS
                        .iter()
                        .filter_map(|k| lower[i..].find(&format!(" {k}")))
                        .min()
                        .map(|k| i + k)
                        .unwrap_or(text.len());
                    o.delims = text[i..end].chars().collect();
                    i = end;
                }
                _ => {
                    let end = text[i..].find(' ').map(|k| i + k).unwrap_or(text.len());
                    let value = &text[i..end];
                    if *key == "skip=" {
                        o.skip = value.parse().ok()?;
                    } else {
                        o.tokens.clear();
                        let value = match value.strip_suffix('*') {
                            Some(v) => {
                                o.star = true;
                                v
                            }
                            None => value,
                        };
                        for part in value.split(',').filter(|p| !p.is_empty()) {
                            match part.split_once('-') {
                                Some((a, b)) => o.tokens.extend(a.parse::<usize>().ok()?..=b.parse::<usize>().ok()?),
                                None => o.tokens.push(part.parse().ok()?),
                            }
                        }
                        o.tokens.sort_unstable();
                        o.tokens.dedup();
                    }
                    i = end;
                }
            }
        }
        Some(o)
    }

    /// The values of one line: the requested tokens, then (with `*`) the rest of the line.
    fn tokenize(&self, line: &str) -> Option<Vec<String>> {
        let is_delim = |c: char| self.delims.contains(&c);
        let mut fields: Vec<(usize, usize)> = Vec::new();
        let mut start = None;
        for (i, c) in line.char_indices() {
            match (is_delim(c), start) {
                (true, Some(s)) => {
                    fields.push((s, i));
                    start = None;
                }
                (false, None) => start = Some(i),
                _ => {}
            }
        }
        if let Some(s) = start {
            fields.push((s, line.len()));
        }
        if fields.is_empty() {
            return None;
        }
        let mut row: Vec<String> = self
            .tokens
            .iter()
            .map(|&t| fields.get(t - 1).map(|&(a, b)| line[a..b].to_string()).unwrap_or_default())
            .collect();
        if self.star {
            let after = self.tokens.last().copied().unwrap_or(0);
            row.push(fields.get(after).map(|&(a, _)| line[a..].to_string()).unwrap_or_default());
        }
        if row.iter().all(String::is_empty) {
            return None;
        }
        Some(row)
    }
}

/// The FOR variable `k` letters after `var`, for the extra tokens of `/F`.
fn offset_var(var: char, k: usize) -> char {
    char::from_u32(var as u32 + k as u32).unwrap_or(var)
}

/// True when the line ends with a caret that is neither quoted nor escaped.
fn ends_with_continuation(text: &str) -> bool {
    let mut in_quote = false;
    let mut escaped = false;
    let mut last_caret = false;
    for c in text.chars() {
        last_caret = false;
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '"' => in_quote = !in_quote,
            '^' if !in_quote => {
                escaped = true;
                last_caret = true;
            }
            _ => {}
        }
    }
    last_caret
}

/// Removes every double quote, as cmd does for path arguments.
pub(crate) fn strip_quotes(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains('"') { s.replace('"', "").into() } else { s.into() }
}

/// An integer as IF and FOR /L read it: optional sign, decimal, `0x` hex or leading-zero octal.
pub(crate) fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, digits) = match s.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if digits.is_empty() {
        return None;
    }
    let v = crate::arith::parse_number(digits).ok()?;
    Some(if neg { -v } else { v })
}

/// IF comparisons: `==` compares strings; the others compare numbers when both sides are numbers.
fn compare(l: &str, op: CmpOp, r: &str, ignore_case: bool) -> bool {
    let (l2, r2) = if ignore_case { (l.to_lowercase(), r.to_lowercase()) } else { (l.to_string(), r.to_string()) };
    if op == CmpOp::Eq {
        return l2 == r2;
    }
    let ord = match (parse_int(l), parse_int(r)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => linguistic(l, r, ignore_case),
    };
    use std::cmp::Ordering::*;
    match op {
        CmpOp::Eq | CmpOp::Equ => ord == Equal,
        CmpOp::Neq => ord != Equal,
        CmpOp::Lss => ord == Less,
        CmpOp::Leq => ord != Greater,
        CmpOp::Gtr => ord == Greater,
        CmpOp::Geq => ord != Less,
    }
}

/// The order cmd.exe's IF puts two strings in (it asks Windows' `lstrcmp`/`lstrcmpi`, a linguistic
/// comparison): punctuation before digits before letters, letters case-blind first, and only on a
/// tie lower case before upper case (`"a" LSS "B"`, `"B" GTR "a"`, `"a" LSS "A"`). An approximation
/// of the Windows sort tables, checked against cmd.exe for ASCII.
fn linguistic(l: &str, r: &str, ignore_case: bool) -> std::cmp::Ordering {
    let key = |c: char| {
        let class = if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        };
        (class, c.to_lowercase().next().unwrap_or(c))
    };
    // Word sort: a hyphen or an apostrophe only counts when everything else is equal.
    let ignored = |c: &char| *c == '-' || *c == '\'';
    let primary = l.chars().filter(|c| !ignored(c)).map(key).cmp(r.chars().filter(|c| !ignored(c)).map(key));
    if primary != std::cmp::Ordering::Equal {
        return primary;
    }
    // Lower case sorts first: compare with the case bit flipped.
    let tie = |c: char| if c.is_uppercase() { 1 } else { 0 };
    let case = l.chars().filter(|c| !ignored(c)).map(tie).cmp(r.chars().filter(|c| !ignored(c)).map(tie));
    if case != std::cmp::Ordering::Equal && !ignore_case {
        return case;
    }
    l.chars().filter(ignored).count().cmp(&r.chars().filter(ignored).count())
}

/// Whether a bare name is one of the devices every directory has (`CON`, `NUL`, `PRN`, `AUX`,
/// `COM1`…`COM9`, `LPT1`…`LPT9`).
fn is_device(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    matches!(stem, "CON" | "NUL" | "PRN" | "AUX")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// One line from a reader, without its line ending; `None` at the end. Bytes that are not UTF-8
/// are read as Latin-1, as everywhere else.
fn read_one_line(reader: &mut dyn BufRead) -> Option<String> {
    let mut line = Vec::new();
    match reader.read_until(b'\n', &mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => {
            while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                line.pop();
            }
            Some(decode(&line))
        }
    }
}

/// The identity [`Interpreter::write`] gives this process's own standard output when its pipe
/// broke: no shared file has it.
const CONSOLE_SINK: usize = usize::MAX;

/// The identity of a shared file, to tell which pipe broke.
fn sink_id(f: &SharedFile) -> usize {
    Rc::as_ptr(f) as *const () as usize
}

/// An association's open command for a file: `%1` and `%L` become the file's full path, `%*` the
/// arguments, `%2`…`%9` single arguments.
fn open_command_line(command: &str, path: &str, rest: &str) -> String {
    let args = split_program_args(rest);
    let mut out = String::new();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('1' | 'l' | 'L') => {
                chars.next();
                out.push_str(path);
            }
            Some('*') => {
                // cmd.exe keeps the arguments' leading separator: `[%*]` gives `[ a b]`.
                chars.next();
                out.push_str(rest);
            }
            Some(d @ '2'..='9') => {
                chars.next();
                if let Some(a) = args.get(d as usize - '2' as usize) {
                    out.push_str(a);
                }
            }
            _ => out.push('%'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_found_forward_first_then_from_the_top() {
        let s = Script::from_text("C:\\t.bat", ":a\r\necho\r\n:B extra\r\n:a\r\n");
        assert_eq!(s.find_label("a", 1), Some(3));
        assert_eq!(s.find_label(":b", 0), Some(2));
        assert_eq!(s.find_label("A", 4), Some(0));
        assert_eq!(s.find_label("missing", 0), None);
    }

    #[test]
    fn command_com_finds_labels_from_the_top_by_their_first_eight_characters() {
        let s = Script::from_text("C:\\t.bat", ":dup\r\n:LongLabel2\r\n:end:\r\n:end x\r\n:dup\r\n");
        assert_eq!(s.find_dos_label("dup"), Some(0));
        assert_eq!(s.find_dos_label("longlabel1"), Some(1));
        assert_eq!(s.find_dos_label(":END"), Some(3));
        assert_eq!(s.find_dos_label("long"), None);
        assert_eq!(s.find_dos_label("missing"), None);
    }

    #[test]
    fn a_shebang_line_is_blanked() {
        let s = Script::from_text("C:\\t.bat", "#!/usr/bin/env cmd\necho hi\n");
        assert_eq!(s.lines, ["", "echo hi"]);
    }

    #[test]
    fn caret_continuation_detection() {
        assert!(ends_with_continuation("echo a ^"));
        assert!(!ends_with_continuation("echo a ^^"));
        assert!(!ends_with_continuation("echo \"a ^"));
    }

    #[test]
    fn comparisons() {
        assert!(compare("5", CmpOp::Lss, "10", false));
        assert!(!compare("\"5\"", CmpOp::Lss, "\"10\"", false));
        assert!(compare("0x10", CmpOp::Equ, "16", false));
        assert!(compare("A", CmpOp::Eq, "a", true));
        assert!(!compare("A", CmpOp::Eq, "a", false));
    }

    #[test]
    fn for_f_options() {
        let o = ForFOptions::parse("tokens=1,3-4* delims=, eol=#").unwrap();
        assert_eq!(o.tokens, [1, 3, 4]);
        assert!(o.star);
        assert_eq!(o.delims, [',']);
        assert_eq!(o.eol, Some('#'));
        assert_eq!(o.tokenize("a,b,c,d,e,f").unwrap(), ["a", "c", "d", "e,f"]);
        let o = ForFOptions::parse("tokens=* delims=").unwrap();
        assert_eq!(o.tokenize("  keep  all ").unwrap(), ["  keep  all "]);
        let o = ForFOptions::parse("delims= ").unwrap();
        assert_eq!(o.delims, [' ']);
    }
}
