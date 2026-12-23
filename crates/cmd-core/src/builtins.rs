//! The internal commands of cmd.

use crate::argv::split_batch_args;
use crate::arith::{self, ArithVars};
use crate::expand;
use crate::host::{Host, LinkKind};
use crate::interp::{Dialect, Flow, Interpreter, Io, parse_int, strip_quotes};
use crate::parse::is_delim;
use crate::registry::{Data, KeyPath, Registry};
use crate::winpath;

/// Whether a path names the NUL device, which reads as an empty file.
fn is_nul(path: &str) -> bool {
    winpath::file_name(path).eq_ignore_ascii_case("nul")
}

/// The commands that set ERRORLEVEL to 0 on success in a `.cmd` file (spec §5.3).
const CLEARS_IN_CMD: &[&str] = &["SET", "PATH", "PROMPT", "ASSOC", "FTYPE", "DPATH", "APPEND"];

/// The internal commands that set ERRORLEVEL to 0 on success in any batch file; the others leave it
/// alone (recorded from cmd.exe, spec §5.3).
const RESETS_ON_SUCCESS: &[&str] = &[
    "MD", "MKDIR", "CD", "CHDIR", "TYPE", "COPY", "DEL", "ERASE", "SETLOCAL", "PUSHD", "POPD", "VERIFY", "VER", "REN",
    "RENAME", "MOVE", "RD", "RMDIR", "DIR", "VOL", "CHCP", "MKLINK", "DATE", "TIME",
];

const BUILTINS: &[&str] = &[
    "ASSOC", "DPATH", "FTYPE", "MKLINK", "BREAK", "CALL", "CD", "CHDIR", "CHCP", "CLS", "COLOR", "COPY", "DATE", "DEL",
    "DIR", "ECHO", "ENDLOCAL", "ERASE", "EXIT", "FOR", "GOTO", "IF", "MD", "MKDIR", "MOVE", "PATH", "PAUSE", "POPD",
    "PROMPT", "PUSHD", "RD", "REM", "REN", "RENAME", "RMDIR", "SET", "SETLOCAL", "SHIFT", "START", "TIME", "TITLE",
    "TYPE", "VER", "VERIFY", "VOL",
];

/// Commands that exist only with command extensions (cmd.exe), not in COMMAND.COM.
const EXTENSION_ONLY: &[&str] =
    &["ASSOC", "DPATH", "FTYPE", "MKLINK", "COLOR", "ENDLOCAL", "POPD", "PUSHD", "SETLOCAL", "START", "TITLE", "CHDIR"];

/// The names of every internal command.
#[cfg(test)]
pub(crate) fn names() -> &'static [&'static str] {
    BUILTINS
}

/// True when `name` is an internal command.
pub fn is_builtin(name: &str, extensions: bool) -> bool {
    let upper = name.to_uppercase();
    BUILTINS.contains(&upper.as_str()) && (extensions || !EXTENSION_ONLY.contains(&upper.as_str()) || upper == "CHDIR")
}

/// The words of an argument string, quotes removed.
fn words(rest: &str) -> Vec<String> {
    split_batch_args(rest).into_iter().map(|w| strip_quotes(&w).into_owned()).collect()
}

/// Splits `/X` switches (case-insensitive, upper-cased) from the other arguments.
fn switches(rest: &str) -> (Vec<String>, Vec<String>) {
    let mut flags = Vec::new();
    let mut args = Vec::new();
    for w in split_batch_args(rest) {
        if let Some(switch) = w.strip_prefix('/') {
            // `/s/q` is two switches.
            flags.extend(switch.split('/').filter(|s| !s.is_empty()).map(str::to_uppercase));
        } else {
            args.push(strip_quotes(&w).into_owned());
        }
    }
    (flags, args)
}

/// Formats a byte count with thousands separators, as DIR prints it.
pub(crate) fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

struct Vars<'a, H: Host>(&'a mut Interpreter<H>);

impl<H: Host> ArithVars for Vars<'_, H> {
    fn get(&self, name: &str) -> Option<String> {
        self.0.lookup(name)
    }
    fn set(&mut self, name: &str, value: i32) {
        self.0.env.set(name, &value.to_string());
    }
}

impl<H: Host> Interpreter<H> {
    fn ok(&mut self) -> Flow {
        self.last_code = 0;
        Flow::Next
    }

    fn fail(&mut self, io: &Io, msg: &str) -> Flow {
        if !msg.is_empty() {
            self.errln(io, msg);
        }
        self.last_code = 1;
        self.errorlevel = 1;
        Flow::Next
    }

    /// Runs `name` if it is an internal command.
    pub(crate) fn builtin(&mut self, name: &str, rest: &str, io: &Io) -> Option<Flow> {
        if !is_builtin(name, self.extensions) {
            return None;
        }
        if crate::help::asks_for_help(rest) {
            return Some(self.show_help(name, io));
        }
        let before = self.errorlevel;
        let flow = self.dispatch(name, rest, io)?;
        if self.dialect == Dialect::Command {
            // COMMAND.COM's internal commands leave ERRORLEVEL alone (recorded from MS-DOS 6.22);
            // CALL, FOR and IF keep what the commands they run set.
            if !matches!(name, "CALL" | "FOR" | "IF") {
                self.errorlevel = before;
            }
            return Some(flow);
        }
        // In a `.cmd` file these clear ERRORLEVEL when they succeed; a `.bat` keeps it (spec §5.3).
        let clears = RESETS_ON_SUCCESS.contains(&name) || (CLEARS_IN_CMD.contains(&name) && self.in_cmd_file());
        if clears && self.last_code == 0 {
            self.errorlevel = 0;
        }
        Some(flow)
    }

    /// `DATE [/T | date]` and `TIME [/T | time]`: show the clock, ask for a new value, set it
    /// (spec §6).
    fn cmd_date_time(&mut self, rest: &str, io: &Io, date: bool) -> Flow {
        let arg = rest.trim_matches(|c: char| is_delim(c));
        let dos = self.dialect == Dialect::Command;
        let now = self.host.now();
        if !dos && arg.eq_ignore_ascii_case("/t") {
            let shown = if date {
                format!("{} ", self.date_string())
            } else {
                match self.env.get("CMD_TIME_FORMAT").filter(|f| !f.is_empty()) {
                    Some(_) => crate::clock::format("HH:mm", &now),
                    None => crate::clock::format("hh:mm tt", &now),
                }
            };
            self.outln(io, &shown);
            return self.ok();
        }
        let order = self.date_order();
        let (current, prompt, refused) = match (dos, date) {
            (false, true) => (
                format!("The current date is: {} ", self.date_string()),
                format!("Enter the new date: ({}) ", order.hint()),
                "The system cannot accept the date entered.",
            ),
            (false, false) => (
                format!("The current time is: {}", self.time_string()),
                "Enter the new time: ".to_string(),
                "The system cannot accept the time entered.",
            ),
            // MS-DOS's texts (COMMAND.SKL, messages 1032-1037; 1031/1035 for a refusal).
            (true, true) => (
                format!("Current date is {}", crate::clock::format("ddd MM-dd-yyyy", &now)),
                format!("Enter new date ({}): ", order.hint()),
                "Invalid date",
            ),
            (true, false) => {
                let half = if now.hour < 12 { "a" } else { "p" };
                (
                    format!("Current time is {}{half}", crate::clock::format("h:mm:ss.cc", &now)),
                    "Enter new time: ".to_string(),
                    "Invalid time",
                )
            }
        };
        let mut typed = (!arg.is_empty()).then(|| arg.to_string());
        if typed.is_none() {
            self.outln(io, &current);
        }
        loop {
            if let Some(text) = typed.take() {
                let parsed =
                    if date { order.parse(&text, &self.host.now()) } else { crate::clock::parse_time(&text, &now) };
                match parsed {
                    Some(t) => {
                        if self.host.set_clock(t).is_err() {
                            return self.fail(io, "A required privilege is not held by the client.");
                        }
                        return self.ok();
                    }
                    // cmd.exe says so on stdout and asks again.
                    None => self.outln(io, refused),
                }
            }
            self.out(io, &prompt);
            let console = matches!(io.stdin, crate::host::Source::Console);
            let Some(line) = self.read_line(io) else {
                return self.fail(io, "");
            };
            if !console {
                self.outln(io, "");
            }
            if line.trim().is_empty() {
                return self.ok();
            }
            typed = Some(line);
        }
    }

    /// `command /?`: the command's usage instead of running it.
    pub(crate) fn show_help(&mut self, name: &str, io: &Io) -> Flow {
        match crate::help::text(name, self.dialect) {
            Some(text) => {
                for line in text.lines() {
                    self.outln(io, line);
                }
                self.ok()
            }
            None => self.fail(io, &format!("This command is not supported by the help utility.  Try \"{name} /?\".")),
        }
    }

    /// Whether the running batch file is a `.cmd` file.
    fn in_cmd_file(&self) -> bool {
        self.current_script().is_some_and(|(s, _)| s.path.to_ascii_lowercase().ends_with(".cmd"))
    }

    fn dispatch(&mut self, name: &str, rest: &str, io: &Io) -> Option<Flow> {
        Some(match name {
            "ECHO" => self.cmd_echo(rest, io),
            "SET" => self.cmd_set(rest, io),
            "SETLOCAL" => self.cmd_setlocal(rest, io),
            "ENDLOCAL" => {
                self.endlocal();
                self.ok()
            }
            "CALL" => self.cmd_call(rest, io),
            "GOTO" => self.cmd_goto(rest, io),
            "SHIFT" => self.cmd_shift(rest),
            "EXIT" => self.cmd_exit(rest),
            "CD" | "CHDIR" => self.cmd_cd(rest, io),
            "PUSHD" => self.cmd_pushd(rest, io),
            "POPD" => {
                if let Some(dir) = self.dir_stack.pop() {
                    self.set_cwd(&dir);
                    let depth = self.dir_stack.len() + 1;
                    while let Some(&(at, drive)) = self.pushd_shares.last() {
                        if at < depth {
                            break;
                        }
                        self.pushd_shares.pop();
                        let _ = self.host.map_share(drive, None);
                    }
                }
                self.ok()
            }
            "CLS" => {
                match io.stdout {
                    crate::host::Sink::Console => self.host.console_clear(),
                    _ => self.out(io, "\u{0c}"),
                }
                self.ok()
            }
            "TYPE" => self.cmd_type(rest, io),
            "MD" | "MKDIR" => self.cmd_md(rest, io),
            "RD" | "RMDIR" => self.cmd_rd(rest, io),
            "DEL" | "ERASE" => self.cmd_del(rest, io),
            "REN" | "RENAME" => self.cmd_ren(rest, io),
            "COPY" => self.cmd_copy(rest, io),
            "MOVE" => self.cmd_move(rest, io),
            "DIR" => self.cmd_dir(rest, io),
            "VER" => {
                // `ver >nul` is the idiom for resetting ERRORLEVEL to 0.
                self.errorlevel = 0;
                let v = self.version_string();
                self.outln(io, "");
                self.outln(io, &v);
                self.ok()
            }
            "VOL" => {
                let arg = rest.trim().trim_end_matches('\\');
                let drive = match arg.as_bytes() {
                    [] => winpath::drive_of(self.cwd()).unwrap_or('C'),
                    [d, b':'] if d.is_ascii_alphabetic() => d.to_ascii_uppercase() as char,
                    _ => return Some(self.fail(io, "The syntax of the command is incorrect.")),
                };
                if !self.drive_usable(drive, io) {
                    return Some(Flow::Next);
                }
                let volume = self.host.volume(drive).unwrap_or_default();
                let lines: Vec<String> = if self.dialect == Dialect::Command {
                    crate::applets::dos_volume_lines(drive, &volume).into()
                } else {
                    crate::applets::volume_lines(drive, &volume, " ").into()
                };
                for line in lines {
                    self.outln(io, &line);
                }
                self.ok()
            }
            "TITLE" => {
                self.host.console_title(rest.trim());
                self.ok()
            }
            "COLOR" | "BREAK" => self.ok(),
            "CHCP" if self.dialect == Dialect::Command => {
                self.outln(io, "Active code page: 65001");
                self.ok()
            }
            "CHCP" => {
                // 437 and 850 are read and written as such; 65001 is the UTF-8 default (spec §3).
                let arg = rest.trim();
                if !arg.is_empty() {
                    match arg.parse::<u32>() {
                        Ok(65001) => self.set_code_page(None),
                        Ok(n) if crate::codepage::CodePage::from_number(n).is_some() => {
                            self.set_code_page(crate::codepage::CodePage::from_number(n));
                        }
                        _ => return Some(self.fail(io, "Invalid code page")),
                    }
                }
                let number = self.active_code_page();
                self.outln(io, &format!("Active code page: {number}"));
                self.ok()
            }
            "VERIFY" => match rest.trim().to_uppercase().as_str() {
                "" => {
                    self.outln(io, "VERIFY is off.");
                    self.ok()
                }
                "ON" | "OFF" => {
                    self.errorlevel = 0;
                    self.ok()
                }
                _ => self.fail(io, "Must specify ON or OFF."),
            },
            "PATH" => self.cmd_path_like("PATH", "No Path", rest, io),
            // cmd's message for an undefined DPATH is assumed to follow PATH's ("No Path").
            "DPATH" => self.cmd_path_like("DPATH", "No DPath", rest, io),
            "ASSOC" => self.cmd_assoc(rest, io, false),
            "FTYPE" => self.cmd_assoc(rest, io, true),
            "MKLINK" => self.cmd_mklink(rest, io),
            "PROMPT" => {
                let p = rest.trim_start_matches(is_delim);
                // COMMAND.COM drops the variable (its prompt is then the drive and `>`).
                match (p.is_empty(), self.dialect) {
                    (true, Dialect::Command) => {
                        self.env.remove("PROMPT");
                    }
                    (true, Dialect::Cmd) => self.env.set("PROMPT", "$P$G"),
                    (false, _) => self.env.set("PROMPT", p),
                }
                self.ok()
            }
            "PAUSE" => {
                self.out(io, "Press any key to continue . . . ");
                match io.stdin {
                    crate::host::Source::Console => self.host.console_wait_key(),
                    _ => {
                        self.read_line(io);
                    }
                }
                self.outln(io, "");
                self.ok()
            }
            "DATE" => self.cmd_date_time(rest, io, true),
            "TIME" => self.cmd_date_time(rest, io, false),
            "START" => self.cmd_start(rest, io),
            // Parsed by phase 2; reaching here means the line was e.g. `if` alone.
            "IF" | "FOR" => self.fail(io, "The syntax of the command is incorrect."),
            "REM" => self.ok(),
            _ => return None,
        })
    }

    fn cmd_echo(&mut self, rest: &str, io: &Io) -> Flow {
        let Some(first) = rest.chars().next() else {
            let state = if self.echo { "on" } else { "off" };
            let stop = if self.dialect == Dialect::Command { "" } else { "." };
            self.outln(io, &format!("ECHO is {state}{stop}"));
            return self.ok();
        };
        let after = &rest[first.len_utf8()..];
        if is_delim(first) {
            let word = after.trim();
            if word.is_empty() {
                let state = if self.echo { "on" } else { "off" };
                let stop = if self.dialect == Dialect::Command { "" } else { "." };
                self.outln(io, &format!("ECHO is {state}{stop}"));
                return self.ok();
            }
            if word.eq_ignore_ascii_case("on") {
                self.echo = true;
                return self.ok();
            }
            if word.eq_ignore_ascii_case("off") {
                self.echo = false;
                return self.ok();
            }
        }
        self.outln(io, after);
        self.ok()
    }

    fn cmd_set(&mut self, rest: &str, io: &Io) -> Flow {
        let r = rest.trim_start_matches([' ', '\t']);
        if r.is_empty() {
            let lines: Vec<String> = self.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            for l in lines {
                self.outln(io, &l);
            }
            return self.ok();
        }
        let lower = r.to_lowercase();
        if self.extensions && lower.starts_with("/a") {
            let expr = &r[2..];
            return match arith::evaluate(expr, &mut Vars(self)) {
                Ok(v) => {
                    if !self.in_batch() {
                        self.out(io, &v.to_string());
                    }
                    self.ok()
                }
                Err(e) => {
                    self.fail(io, &e.to_string());
                    self.errorlevel = e.code();
                    self.last_code = e.code();
                    Flow::Next
                }
            };
        }
        if self.extensions && lower.starts_with("/p") {
            let body = unquote_assignment(r[2..].trim_start());
            let Some((name, prompt)) = body.split_once('=') else {
                return self.fail(io, "The syntax of the command is incorrect.");
            };
            let name = name.to_string();
            self.out(io, prompt);
            return match self.read_line(io) {
                Some(line) if !line.is_empty() => {
                    self.env.set(&name, &line);
                    self.ok()
                }
                _ => self.fail(io, ""),
            };
        }
        let dos = self.dialect == Dialect::Command;
        // COMMAND.COM knows no `set "x=y"` quoting.
        let body = if dos { r } else { unquote_assignment(r) };
        match body.split_once('=') {
            Some(("", _)) => self.fail(io, "The syntax of the command is incorrect."),
            Some((name, value)) => {
                // COMMAND.COM stores the name in upper case and clears a missing variable silently.
                let name = if dos { name.to_uppercase() } else { name.to_string() };
                let value = value.to_string();
                if dos && value.is_empty() {
                    self.env.remove(&name);
                    return self.ok();
                }
                if value.is_empty() && self.env.get(&name).is_none() {
                    return self.fail(io, &format!("Environment variable {name} not defined"));
                }
                self.env.set(&name, &value);
                self.ok()
            }
            // COMMAND.COM's SET shows only all variables; a name without `=` is a syntax error
            // (recorded from MS-DOS 6.22).
            None if dos && !body.trim().is_empty() => {
                self.errln(io, "Syntax error");
                Flow::Next
            }
            None => {
                let name = body.trim_end().to_string();
                let lines: Vec<String> = self.env.with_prefix(&name).map(|(k, v)| format!("{k}={v}")).collect();
                if lines.is_empty() {
                    return self.fail(io, &format!("Environment variable {name} not defined"));
                }
                for l in lines {
                    self.outln(io, &l);
                }
                self.ok()
            }
        }
    }

    fn cmd_setlocal(&mut self, rest: &str, io: &Io) -> Flow {
        if !self.setlocal() {
            return self.ok();
        }
        let mut errorlevel = 0;
        for w in words(rest) {
            match w.to_uppercase().as_str() {
                "ENABLEEXTENSIONS" => self.extensions = self.dialect == Dialect::Cmd,
                "DISABLEEXTENSIONS" => {
                    self.extensions = false;
                    self.delayed = false;
                }
                "ENABLEDELAYEDEXPANSION" => self.delayed = self.dialect == Dialect::Cmd,
                "DISABLEDELAYEDEXPANSION" => self.delayed = false,
                _ => errorlevel = 1,
            }
        }
        if errorlevel != 0 {
            return self.fail(io, "Invalid parameter to SETLOCAL command");
        }
        if !rest.trim().is_empty() {
            self.errorlevel = 0;
        }
        self.ok()
    }

    fn cmd_call(&mut self, rest: &str, io: &Io) -> Flow {
        let r = rest.trim_start_matches(is_delim);
        if r.is_empty() {
            // `(call )` succeeds and `(call)` fails: the idioms for setting ERRORLEVEL to 0 and 1.
            let code = i32::from(rest.is_empty());
            self.errorlevel = code;
            self.last_code = code;
            return Flow::Next;
        }
        if self.extensions && r.starts_with(':') {
            let end = r.find(|c: char| is_delim(c)).unwrap_or(r.len());
            let (label, args) = (&r[..end], &r[end..]);
            let Some((script, pos)) = self.current_script() else {
                return self.fail(io, "Invalid attempt to call batch label outside of batch script.");
            };
            let Some(line) = script.find_label(label, pos) else {
                return self.fail(io, &format!("The system cannot find the batch label specified - {}", &label[1..]));
            };
            return self.call_batch(script, line + 1, label, args, io);
        }
        // CALL expands percent signs a second time, then runs the command.
        let text = expand::percent(r, self.in_batch(), self);
        let ext = self.extensions;
        let (name, args) = crate::parse::split_command(&text, |n| is_builtin(n, ext));
        let (name, args) = (name.to_string(), args.to_string());
        if matches!(name.to_uppercase().as_str(), "IF" | "FOR" | "REM") {
            return self.fail(
                io,
                &format!(
                    "'{name}' is not recognized as an internal or external command,\noperable program or batch file."
                ),
            );
        }
        // A CALLed batch file sees the caller's ERRORLEVEL (cmd.exe and MS-DOS 6.22); any other command
        // CALLed in cmd starts from 0, so `call echo` leaves 0 behind (recorded from cmd.exe).
        let batch = !is_builtin(&name, ext)
            && self.resolve(&crate::interp::strip_quotes(&name)).is_some_and(|p| {
                let ext = crate::winpath::split_ext(crate::winpath::file_name(&p)).1.to_ascii_lowercase();
                ext == ".bat" || ext == ".cmd"
            });
        if self.dialect == Dialect::Cmd && !batch {
            self.errorlevel = 0;
        }
        self.run_command(&name, &args, io, true)
    }

    fn cmd_goto(&mut self, rest: &str, io: &Io) -> Flow {
        let r = rest.trim_start_matches(is_delim).trim_start_matches(':');
        let end = r.find(|c: char| is_delim(c) || "&|<>+".contains(c)).unwrap_or(r.len());
        let label = &r[..end];
        if label.is_empty() {
            self.errln(io, "No batch label specified to GOTO command.");
            return Flow::Abort;
        }
        if !self.in_batch() {
            return self.ok();
        }
        if self.extensions && label.eq_ignore_ascii_case("eof") {
            return Flow::Return;
        }
        Flow::Goto(label.to_string())
    }

    fn cmd_shift(&mut self, rest: &str) -> Flow {
        let r = rest.trim();
        let from = r.strip_prefix('/').and_then(|n| n.parse().ok()).filter(|_| self.extensions).unwrap_or(0);
        self.shift(from);
        self.ok()
    }

    fn cmd_exit(&mut self, rest: &str) -> Flow {
        let mut w = split_batch_args(rest).into_iter();
        let first = w.next();
        let is_b = first.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("/b"));
        let code_text = if is_b { w.next() } else { first };
        // A bare `EXIT /B` keeps ERRORLEVEL and, like running off the end, hands `cmd /c` the code
        // of the command before it (recorded from cmd.exe).
        if is_b && code_text.is_none() && self.in_batch() {
            return Flow::Return;
        }
        let code = code_text.map(|c| parse_int(&c).unwrap_or(0) as i32).unwrap_or(self.errorlevel);
        if is_b && self.in_batch() {
            self.errorlevel = code;
            self.last_code = code;
            return Flow::Return;
        }
        Flow::Exit(code)
    }

    fn cmd_cd(&mut self, rest: &str, io: &Io) -> Flow {
        let mut r = rest.trim_matches(|c: char| is_delim(c)).to_string();
        let mut switch_drive = false;
        if r.len() >= 2 && r[..2].eq_ignore_ascii_case("/d") {
            switch_drive = true;
            r = r[2..].trim_start_matches(is_delim).to_string();
        }
        let r = strip_quotes(&r).trim_end().to_string();
        if r.is_empty() {
            let cwd = self.cwd().to_string();
            self.outln(io, &cwd);
            return self.ok();
        }
        if r.len() == 2 && r.ends_with(':') {
            let drive = r.as_bytes()[0].to_ascii_uppercase() as char;
            if !self.drive_usable(drive, io) {
                return Flow::Next;
            }
            let d = self.cwd_of(drive);
            self.outln(io, &d);
            return self.ok();
        }
        let target = self.abs(&r);
        if winpath::split_unc(&target).is_some() {
            self.errln(io, &format!("'{r}'"));
            return self.fail(io, "CMD does not support UNC paths as current directories.");
        }
        if winpath::drive_of(&target).is_some_and(|d| !self.drive_usable(d, io)) {
            return Flow::Next;
        }
        if !self.host.metadata(&target).is_some_and(|m| m.is_dir) {
            return self.fail(io, "The system cannot find the path specified.");
        }
        let target = self.host.canonicalize(&target).unwrap_or(target);
        if switch_drive || winpath::drive_of(&target) == winpath::drive_of(self.cwd()) {
            self.set_cwd(&target);
        } else if let Some(d) = winpath::drive_of(&target) {
            self.drive_cwds.insert(d, target);
        }
        self.ok()
    }

    fn cmd_pushd(&mut self, rest: &str, io: &Io) -> Flow {
        let r = strip_quotes(rest.trim()).to_string();
        if r.is_empty() {
            let dirs: Vec<String> = self.dir_stack.iter().rev().cloned().collect();
            for d in dirs {
                self.outln(io, &d);
            }
            return self.ok();
        }
        let mut target = self.abs(&r);
        let mut mapped = None;
        if let Some((server, share, rest)) = winpath::split_unc(&target) {
            // cmd.exe puts the share on the first free letter counting down from Z:; Z: is the
            // host's root here, so the count starts at Y:.
            let taken: Vec<char> = self.host.drives().iter().map(|d| d.letter).collect();
            let Some(letter) = ('D'..='Y').rev().find(|l| !taken.contains(l)) else {
                return self.fail(io, "The system cannot find the path specified.");
            };
            let unc = format!("\\\\{server}\\{share}");
            let rest = rest.to_string();
            if self.host.map_share(letter, Some(&unc)).is_err() {
                return self.fail(io, "The network name cannot be found.");
            }
            mapped = Some(letter);
            target = winpath::normalize(&format!("{letter}:\\{rest}"));
        }
        if winpath::drive_of(&target).is_some_and(|d| !self.drive_usable(d, io)) {
            return Flow::Next;
        }
        if !self.host.metadata(&target).is_some_and(|m| m.is_dir) {
            if let Some(letter) = mapped {
                let _ = self.host.map_share(letter, None);
            }
            return self.fail(io, "The system cannot find the path specified.");
        }
        if let Some(letter) = mapped {
            self.pushd_shares.push((self.dir_stack.len() + 1, letter));
        }
        let target = self.host.canonicalize(&target).unwrap_or(target);
        let old = self.cwd().to_string();
        self.dir_stack.push(old);
        self.set_cwd(&target);
        self.ok()
    }

    fn cmd_type(&mut self, rest: &str, io: &Io) -> Flow {
        let files = words(rest);
        if self.dialect == Dialect::Command {
            return self.type_dos(&files, io);
        }
        if files.is_empty() {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        let mut failed = false;
        for f in files {
            let full = self.resolve_for_reading(&f);
            let name = winpath::file_name(&full).to_string();
            let paths: Vec<String> = if winpath::has_wildcard(&name) {
                let dir = winpath::parent(&full);
                self.matching(&dir, &name, Some(false)).into_iter().map(|n| winpath::join(&dir, &n)).collect()
            } else {
                vec![full]
            };
            if paths.is_empty() {
                self.errln(io, "The system cannot find the file specified.");
                failed = true;
            }
            let many = paths.len() > 1;
            for p in paths {
                if is_nul(&p) {
                    continue;
                }
                match self.host.read_file(&p) {
                    Ok(data) => {
                        if many {
                            let nl = self.host.newline();
                            self.write(&io.stderr, format!("{nl}{}{nl}{nl}{nl}", winpath::file_name(&p)).as_bytes());
                        }
                        // UTF-16 text behind its mark is shown as text (recorded).
                        match data.strip_prefix(&[0xff, 0xfe]) {
                            Some(wide) => self.write(&io.stdout, crate::interp::decode_utf16(wide).as_bytes()),
                            None => self.write(&io.stdout, &data),
                        }
                    }
                    Err(_) => {
                        let msg = if self.host.metadata(&p).is_some_and(|m| m.is_dir) {
                            "Access is denied."
                        } else {
                            "The system cannot find the file specified."
                        };
                        self.errln(io, msg);
                        failed = true;
                    }
                }
            }
        }
        if failed { self.fail(io, "") } else { self.ok() }
    }

    /// MS-DOS 6.22's TYPE: one file, no wildcards, its own messages on the console, and ERRORLEVEL
    /// left alone (recorded).
    fn type_dos(&mut self, files: &[String], io: &Io) -> Flow {
        let message = match files {
            [] => Some("Required parameter missing".to_string()),
            [_, extra, ..] => Some(format!("Too many parameters - {extra}")),
            [f] if winpath::has_wildcard(f) => Some("Invalid filename or file not found".to_string()),
            [f] => {
                let full = self.resolve_for_reading(f);
                match self.host.metadata(&full) {
                    _ if is_nul(&full) => None,
                    Some(m) if m.is_dir => Some(format!("Access denied  - {}", f.to_uppercase())),
                    Some(_) => {
                        // TYPE reads text: it stops at the first Ctrl+Z.
                        let mut data = self.host.read_file(&full).unwrap_or_default();
                        data.truncate(data.iter().position(|&b| b == 0x1a).unwrap_or(data.len()));
                        self.write(&io.stdout, &data);
                        None
                    }
                    None if self.host.metadata(&winpath::parent(&full)).is_none() => {
                        Some(format!("Path not found - {}", f.to_uppercase()))
                    }
                    None => Some(format!("File not found - {}", f.to_uppercase())),
                }
            }
        };
        if let Some(message) = message {
            self.errln(io, &message);
        }
        self.ok()
    }

    fn cmd_md(&mut self, rest: &str, io: &Io) -> Flow {
        let dirs = words(rest);
        if dirs.is_empty() {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        let mut failed = false;
        for d in dirs {
            let full = self.abs(&d);
            if self.host.metadata(&full).is_some() {
                self.errln(io, &format!("A subdirectory or file {d} already exists."));
                failed = true;
                continue;
            }
            // Create every missing level, as command extensions do.
            let mut missing = vec![full.clone()];
            let mut p = winpath::parent(&full);
            while self.host.metadata(&p).is_none() && p.len() > 3 {
                missing.push(p.clone());
                p = winpath::parent(&p);
            }
            for m in missing.iter().rev() {
                if self.host.create_dir(m).is_err() {
                    self.errln(io, "The system cannot find the path specified.");
                    failed = true;
                    break;
                }
            }
        }
        if failed { self.fail(io, "") } else { self.ok() }
    }

    fn remove_tree(&mut self, dir: &str) -> std::io::Result<()> {
        for e in self.host.read_dir(dir)? {
            let p = winpath::join(dir, &e.name);
            if e.info.is_dir { self.remove_tree(&p)? } else { self.host.remove_file(&p)? }
        }
        self.host.remove_dir(dir)
    }

    fn cmd_rd(&mut self, rest: &str, io: &Io) -> Flow {
        let (flags, dirs) = switches(rest);
        let recursive = flags.iter().any(|f| f == "S");
        if dirs.is_empty() {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        let mut failed = false;
        for d in dirs {
            let full = self.abs(&d);
            match self.host.metadata(&full) {
                None => {
                    self.errln(io, "The system cannot find the file specified.");
                    failed = true;
                }
                Some(m) if !m.is_dir => {
                    self.errln(io, "The directory name is invalid.");
                    failed = true;
                }
                Some(_) => {
                    let result = if recursive { self.remove_tree(&full) } else { self.host.remove_dir(&full) };
                    if result.is_err() {
                        self.errln(io, "The directory is not empty.");
                        failed = true;
                    }
                }
            }
        }
        if failed { self.fail(io, "") } else { self.ok() }
    }

    fn cmd_del(&mut self, rest: &str, io: &Io) -> Flow {
        if self.dialect == Dialect::Command {
            return self.del_dos(rest, io);
        }
        let (flags, patterns) = switches(rest);
        let quiet = flags.iter().any(|f| f == "Q");
        let recursive = flags.iter().any(|f| f == "S");
        let force = flags.iter().any(|f| f == "F");
        let each = flags.iter().any(|f| f == "P");
        let filter = AttributeFilter::from_switches(&flags);
        if patterns.is_empty() {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        for p in patterns {
            let mut full = self.abs(&p);
            if self.host.metadata(&full).is_some_and(|m| m.is_dir) {
                full = winpath::join(&full, "*");
            }
            let (dir, pattern) = (winpath::parent(&full), winpath::file_name(&full).to_string());
            if !quiet && !each && (pattern == "*" || pattern == "*.*") {
                let question = format!("{}, Are you sure (Y/N)? ", winpath::join(&dir, "*"));
                if !crate::applets::ask_yes_no(self, io, &question) {
                    continue;
                }
            }
            let mut dirs = vec![dir];
            let mut i = 0;
            let mut matched = 0;
            while i < dirs.len() {
                let d = dirs[i].clone();
                if recursive {
                    let subs: Vec<String> =
                        self.matching(&d, "*", Some(true)).into_iter().map(|s| winpath::join(&d, &s)).collect();
                    dirs.extend(subs);
                }
                // Hidden and system files match too; the attribute filter decides about them.
                let mut entries: Vec<crate::host::DirEntry> = self
                    .host
                    .read_dir(&d)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|e| !e.info.is_dir && winpath::wildcard_match(&pattern, &e.name))
                    .collect();
                entries.sort_by_key(|e| e.name.to_lowercase());
                for entry in entries {
                    matched += 1;
                    let path = winpath::join(&d, &entry.name);
                    let info = entry.info;
                    if !filter.matches(&info) {
                        continue;
                    }
                    if each && !crate::applets::ask_yes_no(self, io, &format!("{path}, Delete (Y/N)? ")) {
                        continue;
                    }
                    if info.readonly {
                        if !force {
                            // cmd.exe names the file on stdout and refuses on stderr.
                            self.outln(io, &path);
                            self.errln(io, "Access is denied.");
                            continue;
                        }
                        let attributes = crate::host::Attributes { readonly: false, ..attributes_of(&info) };
                        let _ = self.host.set_attributes(&path, attributes);
                    }
                    if self.host.remove_file(&path).is_ok() {
                        if recursive && !quiet {
                            self.outln(io, &format!("Deleted file - {path}"));
                        }
                    } else {
                        self.outln(io, &path);
                        self.errln(io, "Access is denied.");
                    }
                }
                i += 1;
            }
            if matched == 0 {
                // DEL reports a miss but leaves ERRORLEVEL alone, as cmd does.
                self.errln(io, &format!("Could Not Find {full}"));
            }
        }
        self.ok()
    }

    /// MS-DOS 6.22's DEL: one name and `/P` only, hidden and system files left alone, a whole folder
    /// only after *Are you sure (Y/N)?*, its messages on the console (recorded).
    fn del_dos(&mut self, rest: &str, io: &Io) -> Flow {
        let mut each = false;
        let mut names = Vec::new();
        for arg in words(rest) {
            if !arg.starts_with('/') {
                names.push(arg);
            } else if arg.eq_ignore_ascii_case("/P") {
                each = true;
            } else {
                self.errln(io, &format!("Invalid switch -  {arg}"));
                return self.ok();
            }
        }
        let name = match names.as_slice() {
            [] => return self.fail(io, "Required parameter missing"),
            [_, extra, ..] => return self.fail(io, &format!("Too many parameters - {extra}")),
            [name] => name,
        };
        let full = self.abs(name);
        let (dir, pattern) = match self.host.metadata(&full) {
            Some(m) if m.is_dir => (full.clone(), "*.*".to_string()),
            _ => (winpath::parent(&full), winpath::file_name(&full).to_string()),
        };
        if self.host.metadata(&dir).is_none_or(|m| !m.is_dir) {
            return self.fail(io, "Path not found");
        }
        if (pattern == "*.*" || pattern == "*") && !self.confirm_whole_folder(io) {
            return self.ok();
        }
        let mut entries: Vec<_> = self
            .host
            .read_dir(&dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| !e.info.is_dir && !e.info.hidden && !e.info.system)
            .filter(|e| winpath::wildcard_match(&pattern, &e.name))
            .collect();
        if entries.is_empty() {
            return self.fail(io, "File not found");
        }
        entries.sort_by_key(|e| e.name.to_lowercase());
        for entry in entries {
            let path = winpath::join(&dir, &entry.name);
            if each && !crate::applets::ask_yes_no(self, io, &format!("{path}, Delete (Y/N)? ")) {
                continue;
            }
            if entry.info.readonly || self.host.remove_file(&path).is_err() {
                self.errln(io, "Access denied");
            }
        }
        self.ok()
    }

    /// *All files in directory will be deleted!* / *Are you sure (Y/N)?* on stdout, the key echoed;
    /// MS-DOS ends the line only after Y (recorded). Another key asks again (hypothesis).
    fn confirm_whole_folder(&mut self, io: &Io) -> bool {
        self.outln(io, "All files in directory will be deleted!");
        loop {
            self.out(io, "Are you sure (Y/N)?");
            let answer = if matches!(io.stdin, crate::host::Source::Console) {
                match self.host.console_read_key(None) {
                    crate::host::Key::Pressed(c) => Some(c),
                    _ => None,
                }
            } else {
                self.read_line(io).and_then(|l| l.trim().chars().next())
            };
            let Some(c) = answer else {
                self.outln(io, "");
                return false;
            };
            self.out(io, &c.to_string());
            match c.to_ascii_lowercase() {
                'y' => {
                    self.outln(io, "");
                    return true;
                }
                'n' => {
                    // Back to the start of the line, without a new one (recorded).
                    self.out(io, "\r");
                    return false;
                }
                _ => self.outln(io, ""),
            }
        }
    }

    fn cmd_ren(&mut self, rest: &str, io: &Io) -> Flow {
        let w = words(rest);
        if w.len() != 2 {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        let full = self.abs(&w[0]);
        let (dir, pattern) = (winpath::parent(&full), winpath::file_name(&full).to_string());
        let names =
            if winpath::has_wildcard(&pattern) { self.matching(&dir, &pattern, None) } else { vec![pattern.clone()] };
        if names.is_empty() || (!winpath::has_wildcard(&pattern) && self.host.metadata(&full).is_none()) {
            return self.fail(io, "The system cannot find the file specified.");
        }
        let mut failed = false;
        for name in names {
            let new_name = rename_with(&name, &w[1]);
            let target = winpath::join(&dir, &new_name);
            if self.host.metadata(&target).is_some() || self.host.rename(&winpath::join(&dir, &name), &target).is_err()
            {
                self.errln(io, "A duplicate file name exists, or the file\ncannot be found.");
                failed = true;
            }
        }
        if failed { self.fail(io, "") } else { self.ok() }
    }

    /// Expands a COPY/MOVE source into files.
    fn sources(&self, pattern: &str) -> Vec<String> {
        let full = self.resolve_for_finding(pattern);
        let name = winpath::file_name(&full).to_string();
        if is_nul(&full) {
            return vec![full];
        }
        if winpath::has_wildcard(&name) {
            let dir = winpath::parent(&full);
            return self.matching(&dir, &name, Some(false)).into_iter().map(|n| winpath::join(&dir, &n)).collect();
        }
        match self.host.metadata(&full) {
            Some(m) if m.is_dir => {
                self.matching(&full, "*", Some(false)).into_iter().map(|n| winpath::join(&full, &n)).collect()
            }
            Some(_) => vec![full],
            None => vec![],
        }
    }

    fn cmd_copy(&mut self, rest: &str, io: &Io) -> Flow {
        // MS-DOS 6.22's texts, and an ERRORLEVEL its internal commands leave alone (recorded).
        let dos = self.dialect == Dialect::Command;
        // COPY reports a malformed command line on stdout (recorded from cmd.exe).
        let syntax = |me: &mut Self, dos_text: &str| {
            if dos {
                me.errln(io, dos_text);
                return me.ok();
            }
            me.outln(io, "The syntax of the command is incorrect.");
            me.fail(io, "")
        };
        let Some(groups) = copy_operands(rest) else { return syntax(self, "Required parameter missing") };
        let (sources, dest) = match groups.as_slice() {
            // MS-DOS joins `a+b` without a destination into `a` (recorded).
            [src] if dos && src.len() > 1 => (src.clone(), CopyOperand { path: src[0].path.clone(), mode: None }),
            [src] => (src.clone(), CopyOperand { path: ".".into(), mode: None }),
            [src, dst] if dst.len() == 1 => (src.clone(), dst[0].clone()),
            _ => return syntax(self, "Too many parameters"),
        };
        let count = |me: &mut Self, copied: usize| {
            if dos {
                me.outln(io, &format!("        {copied} file(s) copied"));
                return me.ok();
            }
            me.outln(io, &format!("        {copied} file(s) copied."));
            if copied == 0 { me.fail(io, "") } else { me.ok() }
        };
        // Each file, how COMMAND lists it (the folder as typed, upper case), and its mode.
        let mut files: Vec<(String, String, Option<CopyMode>)> = Vec::new();
        let mut listed = sources.len() > 1;
        for part in &sources {
            let found = self.sources(&part.path);
            if found.is_empty() {
                if dos && sources.len() > 1 {
                    // A concatenation passes over a source that is not there.
                    continue;
                }
                if dos {
                    self.errln(io, &format!("File not found - {}", fcb_spelling(&part.path)));
                    return count(self, 0);
                }
                self.errln(io, "The system cannot find the file specified.");
                return count(self, 0);
            }
            let typed = &part.path;
            let is_dir = self.host.metadata(&self.abs(typed)).is_some_and(|m| m.is_dir);
            let folder = if is_dir {
                format!("{}\\", typed.trim_end_matches('\\'))
            } else {
                typed[..typed.rfind(['\\', ':']).map_or(0, |k| k + 1)].to_string()
            };
            listed |= is_dir || winpath::has_wildcard(winpath::file_name(typed));
            files.extend(found.into_iter().map(|f| {
                let shown = format!("{folder}{}", winpath::file_name(&f)).to_uppercase();
                (f, shown, part.mode)
            }));
        }
        if files.is_empty() {
            // Every source of a concatenation was missing.
            return count(self, 0);
        }
        let dest_full = self.abs(&dest.path);
        let dest_is_dir = self.host.metadata(&dest_full).is_some_and(|m| m.is_dir);
        let concatenate = !dest_is_dir && (files.len() > 1 || sources.len() > 1);
        if dos && self.host.metadata(&winpath::parent(&dest_full)).is_none_or(|m| !m.is_dir) {
            // Only the message: MS-DOS prints no count here (recorded).
            self.errln(io, "Path not found");
            return self.ok();
        }
        if dos && listed && !concatenate {
            for (_, shown, _) in &files {
                self.outln(io, shown);
            }
        }
        let mut copied = 0;
        if concatenate {
            // A concatenation is ASCII unless told otherwise: each source ends at its first
            // Ctrl+Z, and the result gets one.
            let mut data = Vec::new();
            for (f, shown, mode) in &files {
                self.outln(io, if dos { shown } else { winpath::file_name(f) });
                let bytes = self.host.read_file(f).unwrap_or_default();
                data.extend(read_as(bytes, mode.unwrap_or(CopyMode::Ascii)));
            }
            finish_as(&mut data, dest.mode.unwrap_or(CopyMode::Ascii));
            let ok = self.host.create_file(&dest_full, false).and_then(|mut out| out.write_all(&data)).is_ok();
            copied = ok as usize;
        } else {
            for (f, _, mode) in &files {
                let target =
                    if dest_is_dir { winpath::join(&dest_full, winpath::file_name(f)) } else { dest_full.clone() };
                if target.eq_ignore_ascii_case(f) {
                    self.errln(
                        io,
                        if dos {
                            "File cannot be copied onto itself"
                        } else {
                            "The file cannot be copied onto itself."
                        },
                    );
                    continue;
                }
                let (src_mode, dst_mode) = (mode.unwrap_or(CopyMode::Binary), dest.mode.unwrap_or(CopyMode::Binary));
                let done = if is_nul(f) {
                    // `copy nul x` makes an empty file.
                    self.host.create_file(&target, false).is_ok()
                } else if src_mode == CopyMode::Binary && dst_mode == CopyMode::Binary {
                    self.host.copy_file(f, &target).is_ok()
                } else {
                    let mut data = read_as(self.host.read_file(f).unwrap_or_default(), src_mode);
                    finish_as(&mut data, dst_mode);
                    self.host.create_file(&target, false).and_then(|mut out| out.write_all(&data)).is_ok()
                };
                if done {
                    copied += 1;
                }
            }
        }
        count(self, copied)
    }

    fn cmd_move(&mut self, rest: &str, io: &Io) -> Flow {
        let (_, args) = switches(rest);
        if args.len() != 2 {
            return self.fail(io, "The syntax of the command is incorrect.");
        }
        let src = self.abs(&args[0]);
        let dest = self.abs(&args[1]);
        let name = winpath::file_name(&src).to_string();
        let sources: Vec<String> = if winpath::has_wildcard(&name) {
            let dir = winpath::parent(&src);
            self.matching(&dir, &name, None).into_iter().map(|n| winpath::join(&dir, &n)).collect()
        } else if self.host.metadata(&src).is_some() {
            vec![src.clone()]
        } else {
            vec![]
        };
        if sources.is_empty() {
            return self.fail(io, "The system cannot find the file specified.");
        }
        let dest_is_dir = self.host.metadata(&dest).is_some_and(|m| m.is_dir);
        let mut moved = 0;
        let mut dirs = false;
        for s in &sources {
            dirs |= self.host.metadata(s).is_some_and(|m| m.is_dir);
            let target = if dest_is_dir { winpath::join(&dest, winpath::file_name(s)) } else { dest.clone() };
            if self.host.metadata(&target).is_some_and(|m| !m.is_dir) {
                let _ = self.host.remove_file(&target);
            }
            if self.host.rename(s, &target).is_ok() {
                moved += 1;
            }
        }
        let what = if dirs && sources.len() == 1 { "dir(s)" } else { "file(s)" };
        self.outln(io, &format!("        {moved} {what} moved."));
        if moved == 0 { self.fail(io, "") } else { self.ok() }
    }

    fn cmd_dir(&mut self, rest: &str, io: &Io) -> Flow {
        if self.dialect == Dialect::Command {
            return self.dir_dos(rest, io);
        }
        // DIRCMD's switches come first; the command line's follow them.
        let preset = self.env.get("DIRCMD").unwrap_or("").to_string();
        let (mut flags, _) = switches(&preset);
        let (line_flags, args) = switches(rest);
        flags.extend(line_flags);
        let opts = DirOptions::parse(&flags);
        let target = args.first().cloned().unwrap_or_else(|| ".".into());
        let mut full = self.abs(&target);
        if winpath::drive_of(&full).is_some_and(|d| !self.drive_usable(d, io)) {
            return Flow::Next;
        }
        let mut pattern = "*".to_string();
        if !self.host.metadata(&full).is_some_and(|m| m.is_dir) {
            pattern = winpath::file_name(&full).to_string();
            full = winpath::parent(&full);
        }
        let volume = winpath::drive_of(&full).and_then(|d| self.host.volume(d));
        let mut dirs = vec![full.clone()];
        let mut found_any = false;
        let (mut total_files, mut total_bytes, mut total_dirs) = (0u64, 0u64, 0u64);
        let mut i = 0;
        let mut pager = (opts.pause && matches!(io.stdout, crate::host::Sink::Console))
            .then(|| self.host.console_size())
            .flatten()
            .map(|(_, rows)| (usize::from(rows).saturating_sub(1).max(1), 0usize));
        let mut say = |me: &mut Self, line: &str| {
            if let Some((page, used)) = pager.as_mut() {
                if *used >= *page {
                    me.out(io, "Press any key to continue . . . ");
                    let _ = me.host.console_read_key(None);
                    me.outln(io, "");
                    *used = 0;
                }
                *used += 1;
            }
            me.outln(io, line);
        };
        if !opts.bare {
            let drive = winpath::drive_of(&full).unwrap_or('C');
            let lines = crate::applets::volume_lines(drive, &volume.clone().unwrap_or_default(), " ");
            for l in lines {
                say(self, &l);
            }
        }
        let columns = self.host.console_size().map_or(80, |(c, _)| usize::from(c));
        while i < dirs.len() {
            let d = dirs[i].clone();
            let mut entries = self.host.read_dir(&d).unwrap_or_default();
            entries.sort_by_key(|e| e.name.to_lowercase());
            if opts.recursive {
                dirs.extend(
                    entries.iter().filter(|e| e.info.is_dir && !e.info.hidden).map(|e| winpath::join(&d, &e.name)),
                );
            }
            let mut shown: Vec<crate::host::DirEntry> = entries
                .into_iter()
                .filter(|e| winpath::wildcard_match(&pattern, &e.name) && opts.filter.matches(&e.info))
                .collect();
            // `.` and `..` head a listing of every name in a folder below a root.
            let is_root = winpath::split_drive(&d).1.trim_matches('\\').is_empty();
            if !opts.bare && !is_root && (pattern == "*" || pattern == "*.*") {
                let dot = |name: &str| crate::host::DirEntry {
                    name: name.to_string(),
                    info: crate::host::FileInfo {
                        is_dir: true,
                        modified: self.host.metadata(&d).and_then(|m| m.modified),
                        ..Default::default()
                    },
                };
                if opts.filter.matches(&dot(".").info) {
                    shown.insert(0, dot(".."));
                    shown.insert(0, dot("."));
                }
            }
            if shown.is_empty() {
                i += 1;
                continue;
            }
            if let Some(order) = &opts.order {
                order.sort(&mut shown);
            }
            found_any = true;
            if !opts.bare {
                say(self, "");
                say(self, &format!(" Directory of {d}"));
                say(self, "");
            }
            let (mut files, mut bytes) = (0u64, 0u64);
            for e in &shown {
                if e.info.is_dir {
                    total_dirs += 1;
                } else {
                    files += 1;
                    bytes += e.info.size;
                }
            }
            if opts.bare {
                for e in &shown {
                    let line = if opts.recursive { winpath::join(&d, &e.name) } else { e.name.clone() };
                    say(self, &line);
                }
            } else if opts.wide {
                let cells: Vec<String> = shown
                    .iter()
                    .map(|e| if e.info.is_dir { format!("[{}]", e.name) } else { e.name.clone() })
                    .collect();
                let width = cells.iter().map(|c| c.chars().count()).max().unwrap_or(0) + 2;
                let per_row = (columns / width).max(1);
                for row in cells.chunks(per_row) {
                    let line: String = row.iter().map(|c| format!("{c:<width$}")).collect();
                    say(self, &line);
                }
            } else {
                for e in &shown {
                    let configured = e.info.modified.and_then(|t| {
                        let time = if self.env.get("CMD_TIME_FORMAT").is_some_and(|f| !f.is_empty()) {
                            crate::clock::format("HH:mm", &t)
                        } else {
                            crate::clock::format("hh:mm tt", &t)
                        };
                        self.short_date(&t).map(|d| format!("{d:<10}  {time:<8}"))
                    });
                    let stamp = configured.or_else(|| {
                        e.info.modified.map(|t| {
                            let (h, ampm) = match t.hour {
                                0 => (12, "AM"),
                                1..=11 => (t.hour, "AM"),
                                12 => (12, "PM"),
                                h => (h - 12, "PM"),
                            };
                            format!("{:02}/{:02}/{:04}  {:02}:{:02} {ampm}", t.month, t.day, t.year, h, t.minute)
                        })
                    });
                    let stamp = stamp.unwrap_or_else(|| " ".repeat(20));
                    let size = if e.info.is_dir {
                        "<DIR>         ".to_string()
                    } else {
                        format!("{:>14}", grouped(e.info.size))
                    };
                    say(self, &format!("{stamp}    {size} {}", e.name));
                }
            }
            if !opts.bare {
                say(self, &format!("{:>16} File(s) {:>14} bytes", files, grouped(bytes)));
            }
            total_files += files;
            total_bytes += bytes;
            i += 1;
        }
        if !found_any {
            return self.fail(io, "File Not Found");
        }
        if !opts.bare {
            if opts.recursive {
                say(self, "");
                say(self, "     Total Files Listed:");
                say(self, &format!("{:>16} File(s) {:>14} bytes", total_files, grouped(total_bytes)));
            }
            if let Some(v) = &volume {
                say(self, &format!("{:>16} Dir(s)  {:>14} bytes free", total_dirs, grouped(v.free)));
            }
        }
        self.ok()
    }

    /// MS-DOS 6.22's DIR (recorded): the `NAME     EXT   size mm-dd-yy  hh:mmx` listing in upper case,
    /// folders counted with the files, `/W` columns, `/S` with *Total files listed:*, and its own
    /// messages on the console.
    fn dir_dos(&mut self, rest: &str, io: &Io) -> Flow {
        let preset = self.env.get("DIRCMD").unwrap_or("").to_string();
        let mut flags = Vec::new();
        let mut args = Vec::new();
        for word in split_batch_args(&preset).into_iter().chain(split_batch_args(rest)) {
            let Some(switches) = word.strip_prefix('/') else {
                args.push(strip_quotes(&word).into_owned());
                continue;
            };
            for typed in switches.split('/').filter(|s| !s.is_empty()) {
                let upper = typed.to_uppercase();
                let name = upper.strip_prefix('-').unwrap_or(&upper);
                if !matches!(name.chars().next(), Some('P' | 'W' | 'A' | 'O' | 'S' | 'B' | 'L' | 'C')) {
                    self.errln(io, &format!("Invalid switch -  /{typed}"));
                    return self.ok();
                }
                if let Some(keys) = name.strip_prefix('O') {
                    let bad: String =
                        keys.trim_start_matches(':').chars().filter(|c| !"NESDGC-".contains(*c)).collect();
                    if !bad.is_empty() {
                        self.errln(io, &format!("Parameter format not correct - {bad}"));
                        return self.ok();
                    }
                }
                flags.push(upper);
            }
        }
        let opts = DirOptions::parse(&flags);
        let lower = flags.iter().any(|f| f == "L");
        let case = |name: &str| if lower { name.to_lowercase() } else { name.to_uppercase() };
        let target = args.first().cloned().unwrap_or_else(|| ".".into());
        let mut full = self.abs(&target);
        let mut pattern = "*".to_string();
        if !self.host.metadata(&full).is_some_and(|m| m.is_dir) {
            pattern = winpath::file_name(&full).to_string();
            full = winpath::parent(&full);
        }
        let drive = winpath::drive_of(&full).unwrap_or('C');
        let volume = self.host.volume(drive);
        let header = !opts.bare;
        if header {
            for line in crate::applets::dos_volume_lines(drive, &volume.clone().unwrap_or_default()) {
                self.outln(io, &line);
            }
        }
        if self.host.metadata(&full).is_none_or(|m| !m.is_dir) {
            self.errln(io, "Path not found");
            return self.ok();
        }
        let summary = |count: u64, bytes: u64| format!("{count:>9} file(s){:>15} bytes", grouped(bytes));
        let mut dirs = vec![full.clone()];
        let (mut total_count, mut total_bytes) = (0u64, 0u64);
        let mut found_any = false;
        let mut i = 0;
        while i < dirs.len() {
            let d = dirs[i].clone();
            i += 1;
            let mut entries = self.host.read_dir(&d).unwrap_or_default();
            entries.sort_by_key(|e| e.name.to_lowercase());
            if opts.recursive {
                let below =
                    entries.iter().filter(|e| e.info.is_dir && !e.info.hidden).map(|e| winpath::join(&d, &e.name));
                let below: Vec<String> = below.collect();
                dirs.splice(i..i, below);
            }
            let mut shown: Vec<crate::host::DirEntry> = entries
                .into_iter()
                .filter(|e| winpath::wildcard_match(&pattern, &e.name) && opts.filter.matches(&e.info))
                .collect();
            let is_root = winpath::split_drive(&d).1.trim_matches('\\').is_empty();
            if !opts.bare && !is_root && (pattern == "*" || pattern == "*.*") {
                let dot = |name: &str| crate::host::DirEntry {
                    name: name.to_string(),
                    info: crate::host::FileInfo {
                        is_dir: true,
                        modified: self.host.metadata(&d).and_then(|m| m.modified),
                        ..Default::default()
                    },
                };
                if opts.filter.matches(&dot(".").info) {
                    shown.insert(0, dot(".."));
                    shown.insert(0, dot("."));
                }
            }
            if let Some(order) = &opts.order {
                order.sort(&mut shown);
            }
            let heading = |me: &mut Self| {
                if opts.recursive {
                    me.outln(io, "");
                    me.outln(io, &format!("Directory of {}", d.to_uppercase()));
                } else {
                    me.outln(io, &format!(" Directory of {}", d.to_uppercase()));
                }
                me.outln(io, "");
            };
            if shown.is_empty() {
                if header && !opts.recursive {
                    heading(self);
                }
                continue;
            }
            found_any = true;
            if opts.bare {
                for e in &shown {
                    let line = if opts.recursive { winpath::join(&d, &e.name).to_uppercase() } else { case(&e.name) };
                    self.outln(io, &if lower { line.to_lowercase() } else { line });
                }
                continue;
            }
            heading(self);
            if opts.wide {
                let cells: Vec<String> = shown
                    .iter()
                    .map(|e| {
                        if e.info.is_dir {
                            format!("{:<14}", format!("[{}]", case(&e.name)))
                        } else {
                            format!("{:<12}", case(&e.name))
                        }
                    })
                    .collect();
                for row in cells.chunks(5) {
                    self.outln(io, &row.join("\t"));
                }
            } else {
                for e in &shown {
                    self.outln(io, &dos_dir_line(&case(&e.name), &e.info));
                }
            }
            let count = shown.len() as u64;
            let bytes: u64 = shown.iter().filter(|e| !e.info.is_dir).map(|e| e.info.size).sum();
            self.outln(io, &summary(count, bytes));
            total_count += count;
            total_bytes += bytes;
        }
        if !found_any {
            // DIR /B of MS-DOS 6.22 says nothing when nothing matches (recorded).
            if !opts.bare {
                self.errln(io, "File not found");
            }
            return self.ok();
        }
        if !opts.bare {
            if opts.recursive {
                self.outln(io, "");
                self.outln(io, "Total files listed:");
                self.outln(io, &summary(total_count, total_bytes));
            }
            if let Some(v) = &volume {
                self.outln(io, &format!("{:>32} bytes free", grouped(v.free)));
            }
        }
        self.ok()
    }

    /// `PATH` and `DPATH`: show, set, or clear (`;`) a search-path variable.
    fn cmd_path_like(&mut self, var: &str, none: &str, rest: &str, io: &Io) -> Flow {
        // `;` is a delimiter, but `PATH ;` alone means "clear".
        if rest.trim() == ";" {
            self.env.remove(var);
            return self.ok();
        }
        let r = rest.trim_start_matches(is_delim).trim_end();
        if r.is_empty() {
            let line = match self.env.get(var) {
                Some(p) => format!("{var}={p}"),
                None => none.to_string(),
            };
            self.outln(io, &line);
        } else if r == ";" {
            self.env.remove(var);
        } else {
            self.env.set(var, r);
        }
        self.ok()
    }

    /// `ASSOC [.ext[=[type]]]` and `FTYPE [type[=[command]]]`: list, show, set or delete. The
    /// tables live in the session; there is no registry behind them.
    fn cmd_assoc(&mut self, rest: &str, io: &Io, file_types: bool) -> Flow {
        let r = rest.trim_matches(|c: char| c == ' ' || c == '\t');
        if r.is_empty() {
            let lines: Vec<String> =
                self.class_table(file_types).into_values().map(|(k, v)| format!("{k}={v}")).collect();
            for l in lines {
                self.outln(io, &l);
            }
            return self.ok();
        }
        let (key, value) = match r.split_once('=') {
            Some((k, v)) => (k.trim_end(), Some(v)),
            None => (r, None),
        };
        let lower = key.to_lowercase();
        match value {
            Some("") => {
                self.store_class(file_types, key, None);
                let table = if file_types { &mut self.file_types } else { &mut self.associations };
                table.remove(&lower);
                self.ok()
            }
            Some(v) => {
                self.store_class(file_types, key, Some(v));
                let table = if file_types { &mut self.file_types } else { &mut self.associations };
                table.insert(lower, (key.to_string(), v.to_string()));
                self.outln(io, &format!("{key}={v}"));
                self.ok()
            }
            None => match self.class_table(file_types).get(&lower).cloned() {
                Some((k, v)) => {
                    self.outln(io, &format!("{k}={v}"));
                    self.ok()
                }
                None if file_types => {
                    self.errln(io, &format!("File type '{key}' not found or no open command associated with it."));
                    self.last_code = 2;
                    self.errorlevel = 2;
                    Flow::Next
                }
                None => self.fail(io, &format!("File association not found for extension {key}")),
            },
        }
    }

    /// The associations (`.ext` → file type) or file types (type → open command): the built-in
    /// ones of this session, overridden by those the registry holds (spec §8).
    fn class_table(&self, file_types: bool) -> std::collections::BTreeMap<String, (String, String)> {
        let mut table = if file_types { self.file_types.clone() } else { self.associations.clone() };
        let registry = self.host.registry_load().map(|t| Registry::from_reg(&t)).unwrap_or_default();
        let Some(classes) = KeyPath::parse("HKCR").and_then(|p| registry.key(&p).cloned()) else { return table };
        for class in &classes.subkeys {
            let value = if file_types {
                let open = ["shell", "open", "command"]
                    .iter()
                    .try_fold(class, |k, n| k.subkeys.iter().find(|s| s.name.eq_ignore_ascii_case(n)));
                open.and_then(|k| k.value("")).filter(|_| !class.name.starts_with('.'))
            } else {
                class.value("").filter(|_| class.name.starts_with('.'))
            };
            if let Some(Data::Sz(v) | Data::ExpandSz(v)) = value {
                table.insert(class.name.to_lowercase(), (class.name.clone(), v.clone()));
            }
        }
        table
    }

    /// Writes an association (`HKCR\.ext`, default value) or a file type's open command
    /// (`HKCR\type\shell\open\command`, default value) into the registry; `None` removes it.
    fn store_class(&mut self, file_types: bool, key: &str, value: Option<&str>) {
        let mut registry = self.host.registry_load().map(|t| Registry::from_reg(&t)).unwrap_or_default();
        let path = if file_types { format!("HKCR\\{key}\\shell\\open\\command") } else { format!("HKCR\\{key}") };
        let Some(path) = KeyPath::parse(&path) else { return };
        match value {
            Some(v) => {
                let data = if file_types { Data::ExpandSz(v.to_string()) } else { Data::Sz(v.to_string()) };
                registry.create_key(&path).0.set_value("", data);
            }
            None if file_types => {
                if let Some(k) = registry.key_mut(&path) {
                    k.remove_value("");
                }
            }
            None => {
                registry.remove_key(&path);
            }
        }
        let _ = self.host.registry_save(&registry.to_reg());
    }

    /// The command that opens a file of this extension, if its association has one.
    pub(crate) fn open_command(&self, ext: &str) -> Option<String> {
        let ext = ext.to_lowercase();
        let (_, file_type) = self.class_table(false).get(&ext)?.clone();
        let (_, command) = self.class_table(true).get(&file_type.to_lowercase())?.clone();
        Some(command)
    }

    /// `MKLINK [[/D] | [/H] | [/J]] link target`
    fn cmd_mklink(&mut self, rest: &str, io: &Io) -> Flow {
        let mut kind = LinkKind::File;
        let mut names = Vec::new();
        for w in split_batch_args(rest) {
            match w.to_uppercase().as_str() {
                "/D" => kind = LinkKind::Directory,
                "/H" => kind = LinkKind::Hard,
                "/J" => kind = LinkKind::Junction,
                s if s.starts_with('/') => return self.fail(io, "The syntax of the command is incorrect."),
                _ => names.push(strip_quotes(&w).into_owned()),
            }
        }
        let [link, target] = names.as_slice() else {
            return self.fail(io, "The syntax of the command is incorrect.");
        };
        let link_path = self.abs(link);
        if self.host.metadata(&link_path).is_some() {
            return self.fail(io, "Cannot create a file when that file already exists.");
        }
        // A symbolic link keeps its target as written; a hard link and a junction name an
        // existing file or directory.
        let host_target = match kind {
            LinkKind::File | LinkKind::Directory => target.clone(),
            LinkKind::Hard | LinkKind::Junction => {
                let t = self.abs(target);
                if self.host.metadata(&t).is_none() {
                    return self.fail(io, "The system cannot find the file specified.");
                }
                t
            }
        };
        match self.host.create_link(&link_path, &host_target, kind) {
            Ok(()) => {
                let what = match kind {
                    LinkKind::File | LinkKind::Directory => "symbolic link",
                    LinkKind::Hard => "Hardlink",
                    LinkKind::Junction => "Junction",
                };
                self.outln(io, &format!("{what} created for {link} <<===>> {target}"));
                self.ok()
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.fail(io, "Cannot create a file when that file already exists.")
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                self.fail(io, "You do not have sufficient privilege to perform this operation.")
            }
            Err(_) => self.fail(io, "The system cannot find the path specified."),
        }
    }

    fn cmd_start(&mut self, rest: &str, io: &Io) -> Flow {
        let mut args = split_batch_args(rest).into_iter().peekable();
        let title = if args.peek().is_some_and(|a| a.starts_with('"')) {
            args.next().map(|t| strip_quotes(&t).into_owned())
        } else {
            None
        };
        let (mut wait, mut here, mut dir) = (false, false, None);
        while let Some(a) = args.peek() {
            if !a.starts_with('/') {
                break;
            }
            let upper = a.to_uppercase();
            let a = a.clone();
            args.next();
            match upper.as_str() {
                "/WAIT" => wait = true,
                "/B" => here = true,
                "/D" => dir = args.next().map(|d| strip_quotes(&d).into_owned()),
                // `/Dpath`, as cmd.exe also takes it.
                _ if upper.starts_with("/D") => dir = Some(strip_quotes(&a[2..]).into_owned()),
                _ => {}
            }
        }
        let cwd = match dir {
            Some(d) => {
                let d = self.abs(&d);
                if !self.host.metadata(&d).is_some_and(|m| m.is_dir) {
                    // Recorded from cmd.exe, ERRORLEVEL included.
                    self.errln(io, "The current directory is invalid.");
                    self.errorlevel = 9084;
                    self.last_code = 9084;
                    return Flow::Next;
                }
                d
            }
            None => self.cwd().to_string(),
        };
        let Some(program) = args.next() else { return self.ok() };
        let rest_args: Vec<String> = args.collect();
        let rest_text = format!(" {}", rest_args.join(" "));
        let bare = strip_quotes(&program).to_string();
        if is_url(&bare) {
            return self.open_document(&bare, &cwd, io);
        }
        let window = (!here).then(|| title.unwrap_or_else(|| bare.clone()));
        let Some(path) = self.resolve_command(&bare) else {
            // `start .`, `start report.pdf` in another folder: anything that exists opens.
            let target = winpath::absolutize(&cwd, |d| self.cwd_of(d), &bare);
            if self.host.metadata(&target).is_some() {
                return self.open_document(&target, &cwd, io);
            }
            return self.fail(io, &format!("The system cannot find the file {bare}."));
        };
        let meta = self.host.metadata(&path);
        let ext = winpath::split_ext(winpath::file_name(&path)).1.to_ascii_lowercase();
        if meta.as_ref().is_some_and(|m| m.is_dir) || !(self.runnable_ext(&ext) || meta.is_some_and(|m| m.executable)) {
            return self.open_document(&path, &cwd, io);
        }
        if ext == ".bat" || ext == ".cmd" {
            let comspec = self.env.get("COMSPEC").unwrap_or("cmd").to_string();
            let text = format!(" /c {}{rest_text}", crate::argv::quote_arg(&path));
            return self.spawn_in(&comspec, &text, io, wait, &cwd, window);
        }
        self.spawn_in(&path, &rest_text, io, wait, &cwd, window)
    }

    /// Whether an extension names a program by itself: one of PATHEXT's, or a Windows program.
    pub(crate) fn runnable_ext(&self, ext: &str) -> bool {
        let pathext = self.env.get("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD").to_ascii_lowercase();
        !ext.is_empty() && (pathext.split(';').any(|e| e == ext) || [".exe", ".com", ".bat", ".cmd"].contains(&ext))
    }

    /// Hands a document, folder or URL to the desktop.
    fn open_document(&mut self, target: &str, cwd: &str, io: &Io) -> Flow {
        match self.host.open_document(target, cwd) {
            Ok(()) => self.ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.fail(io, &format!("The system cannot find the file {}.", winpath::file_name(target)))
            }
            Err(_) => self.fail(io, "No application is associated with the specified file for this operation."),
        }
    }
}

/// `https://…`, `mailto:…`: a scheme of two or more letters, so `C:` stays a drive.
fn is_url(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() >= 2
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

use std::io::Write as _;

/// The `/A[[:]attributes]` selection of DIR and DEL: each letter (`D R H S A I L O`) must be
/// set, or with `-` before it clear. Without `/A` hidden and system files are left out; `/A`
/// alone takes everything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttributeFilter {
    wanted: Vec<(char, bool)>,
}

impl AttributeFilter {
    /// The filter the switches give (`A`, `A:HS`, `A-D`, …, as `switches` upper-cases them).
    pub(crate) fn from_switches(flags: &[String]) -> Self {
        match flags.iter().rev().find(|f| f.starts_with('A')) {
            Some(f) => Self::parse(f[1..].trim_start_matches(':')),
            None => AttributeFilter { wanted: vec![('H', false), ('S', false)] },
        }
    }

    fn parse(spec: &str) -> Self {
        let mut wanted = Vec::new();
        let mut negate = false;
        for c in spec.chars() {
            match c.to_ascii_uppercase() {
                '-' => negate = true,
                l @ ('D' | 'R' | 'H' | 'S' | 'A' | 'I' | 'L' | 'O') => {
                    wanted.push((l, !negate));
                    negate = false;
                }
                _ => negate = false,
            }
        }
        AttributeFilter { wanted }
    }

    pub(crate) fn matches(&self, info: &crate::host::FileInfo) -> bool {
        self.wanted.iter().all(|&(letter, set)| {
            let has = match letter {
                'D' => info.is_dir,
                'R' => info.readonly,
                'H' => info.hidden,
                'S' => info.system,
                'A' => info.archive,
                _ => false,
            };
            has == set
        })
    }
}

/// DIR's switches, after DIRCMD's and the command line's are taken in that order.
struct DirOptions {
    bare: bool,
    recursive: bool,
    wide: bool,
    pause: bool,
    filter: AttributeFilter,
    order: Option<DirOrder>,
}

impl DirOptions {
    fn parse(flags: &[String]) -> Self {
        let mut o = DirOptions {
            bare: false,
            recursive: false,
            wide: false,
            pause: false,
            filter: AttributeFilter::from_switches(&[]),
            order: None,
        };
        for f in flags {
            let (off, name) = match f.strip_prefix('-') {
                Some(n) => (true, n),
                None => (false, f.as_str()),
            };
            match name.chars().next() {
                Some('B') => o.bare = !off,
                Some('S') => o.recursive = !off,
                Some('W') => o.wide = !off,
                Some('P') => o.pause = !off,
                Some('A') if off => o.filter = AttributeFilter::from_switches(&[]),
                Some('A') => o.filter = AttributeFilter::from_switches(std::slice::from_ref(f)),
                Some('O') if off => o.order = None,
                Some('O') => {
                    // Each /O adds its keys after those already given (recorded: DIRCMD=/O-N
                    // and `dir /ON` still sort by -N).
                    let keys = DirOrder::parse(name[1..].trim_start_matches(':'));
                    o.order = Some(match o.order.take() {
                        Some(mut before) => {
                            before.keys.extend(keys.keys);
                            before
                        }
                        None => keys,
                    });
                }
                _ => {}
            }
        }
        o
    }
}

/// DIR's `/O` sort order: keys compared left to right, each ascending or (`-`) descending.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DirOrder {
    keys: Vec<(char, bool)>,
}

impl DirOrder {
    /// `N E S D G`, `-` reversing the next; `/O` alone is `/OGN`.
    fn parse(spec: &str) -> Self {
        let mut keys = Vec::new();
        let mut descending = false;
        for c in spec.chars() {
            match c.to_ascii_uppercase() {
                '-' => descending = true,
                k @ ('N' | 'E' | 'S' | 'D' | 'G') => {
                    keys.push((k, descending));
                    descending = false;
                }
                _ => descending = false,
            }
        }
        if keys.is_empty() {
            keys = vec![('G', false), ('N', false)];
        }
        DirOrder { keys }
    }

    fn compare(&self, a: &crate::host::DirEntry, b: &crate::host::DirEntry) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        for &(key, descending) in &self.keys {
            let ord = match key {
                'G' => b.info.is_dir.cmp(&a.info.is_dir),
                'N' => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                'E' => {
                    let ext = |e: &crate::host::DirEntry| {
                        if e.info.is_dir { String::new() } else { winpath::split_ext(&e.name).1.to_lowercase() }
                    };
                    ext(a).cmp(&ext(b))
                }
                'S' => a.info.size.cmp(&b.info.size),
                'D' => {
                    let at = |e: &crate::host::DirEntry| {
                        e.info
                            .modified
                            .map(|t| (t.year, t.month, t.day, t.hour, t.minute, t.second, e.info.modified_nanos))
                    };
                    at(a).cmp(&at(b))
                }
                _ => Ordering::Equal,
            };
            let ord = if descending { ord.reverse() } else { ord };
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    }

    /// Sorts as cmd.exe's C runtime does: a short list (up to eight entries) by repeatedly moving
    /// the greatest remaining entry to the end, which decides the order of equal keys (recorded:
    /// `/OE` lists `c.txt` before `b.txt`); a longer one stably.
    fn sort(&self, entries: &mut [crate::host::DirEntry]) {
        if entries.len() > 8 {
            entries.sort_by(|a, b| self.compare(a, b));
            return;
        }
        let mut hi = entries.len();
        while hi > 1 {
            let mut max = 0;
            for p in 1..hi {
                if self.compare(&entries[p], &entries[max]) == std::cmp::Ordering::Greater {
                    max = p;
                }
            }
            entries.swap(max, hi - 1);
            hi -= 1;
        }
    }
}

/// The DOS attributes a file has.
fn attributes_of(info: &crate::host::FileInfo) -> crate::host::Attributes {
    crate::host::Attributes { readonly: info.readonly, hidden: info.hidden, system: info.system, archive: info.archive }
}

/// How COPY treats a file: as text ending at the first Ctrl+Z, or as bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyMode {
    Ascii,
    Binary,
}

/// A file named on COPY's command line, with the mode a `/A` or `/B` gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CopyOperand {
    path: String,
    mode: Option<CopyMode>,
}

/// COPY's operands in groups: each group is one argument, its parts joined by `+`. `/A` and `/B`
/// apply to the file they follow and every later one, or before any file to all of them, as
/// recorded from cmd.exe. `None` for an empty command line.
/// One line of MS-DOS 6.22's DIR: the name in 8 and the extension in 3 columns (a longer name as it
/// is), the size in 14 or `<DIR>`, the date as `mm-dd-yy` and the time as `hh:mm` with `a`/`p`.
fn dos_dir_line(name: &str, info: &crate::host::FileInfo) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(k) if k > 0 && name != ".." => (&name[..k], &name[k + 1..]),
        _ => (name, ""),
    };
    let column = if stem.len() <= 8 && ext.len() <= 3 { format!("{stem:<8} {ext:<3}") } else { format!("{name:<12}") };
    let size = if info.is_dir { " <DIR>        ".to_string() } else { format!("{:>14}", grouped(info.size)) };
    let stamp = info
        .modified
        .map(|t| {
            let hour = match t.hour % 12 {
                0 => 12,
                h => h,
            };
            let half = if t.hour < 12 { 'a' } else { 'p' };
            format!(" {:02}-{:02}-{:02}  {hour:>2}:{:02}{half}", t.month, t.day, t.year % 100, t.minute)
        })
        .unwrap_or_default();
    format!("{column}{size}{stamp}")
}

/// A file name as MS-DOS reports one it could not find: upper case, with a `*` widened to the `?`s
/// that fill the rest of the 8-letter name or 3-letter extension (`nosuch*.txt` is `NOSUCH??.TXT`).
fn fcb_spelling(path: &str) -> String {
    let path = path.to_uppercase();
    let name = winpath::file_name(&path);
    let folder = &path[..path.len() - name.len()];
    let widen = |part: &str, width: usize| match part.find('*') {
        Some(k) => format!("{}{}", &part[..k], "?".repeat(width.saturating_sub(k))),
        None => part.to_string(),
    };
    let (stem, ext) = winpath::split_ext(name);
    let ext = ext.strip_prefix('.').unwrap_or(ext);
    let stem = widen(stem, 8);
    if ext.is_empty() { format!("{folder}{stem}") } else { format!("{folder}{stem}.{}", widen(ext, 3)) }
}

fn copy_operands(rest: &str) -> Option<Vec<Vec<CopyOperand>>> {
    let mut groups: Vec<Vec<CopyOperand>> = Vec::new();
    let mut current = None;
    let mut joining = false;
    for word in split_batch_args(rest) {
        if let Some(switch) = word.strip_prefix('/') {
            let mode = match switch.to_ascii_uppercase().as_str() {
                "A" => CopyMode::Ascii,
                "B" => CopyMode::Binary,
                _ => continue,
            };
            current = Some(mode);
            if let Some(last) = groups.last_mut().and_then(|g| g.last_mut()) {
                last.mode = Some(mode);
            }
            continue;
        }
        let parts: Vec<&str> = word.split('+').collect();
        let leading_plus = word.starts_with('+');
        for (k, part) in parts.iter().enumerate() {
            let path = strip_quotes(part).into_owned();
            if path.is_empty() {
                continue;
            }
            let operand = CopyOperand { path, mode: current };
            let join = (k > 0) || (k == 0 && (joining || leading_plus));
            match groups.last_mut() {
                Some(g) if join => g.push(operand),
                _ => groups.push(vec![operand]),
            }
        }
        joining = word.ends_with('+');
    }
    (!groups.is_empty()).then_some(groups)
}

/// A source's bytes as its mode reads them: ASCII stops at the first Ctrl+Z.
fn read_as(mut bytes: Vec<u8>, mode: CopyMode) -> Vec<u8> {
    if mode == CopyMode::Ascii
        && let Some(end) = bytes.iter().position(|&b| b == 0x1a)
    {
        bytes.truncate(end);
    }
    bytes
}

/// An ASCII destination ends with one Ctrl+Z.
fn finish_as(bytes: &mut Vec<u8>, mode: CopyMode) {
    if mode == CopyMode::Ascii {
        bytes.push(0x1a);
    }
}

/// The body of a SET assignment: in `"name=value"rest` only what lies between the first and the
/// last quote counts.
fn unquote_assignment(r: &str) -> &str {
    match r.strip_prefix('"') {
        Some(inner) => match inner.rfind('"') {
            Some(end) => &inner[..end],
            None => inner,
        },
        None => r,
    }
}

/// Applies a REN target pattern to a name: `*` keeps the matching part of the original,
/// `?` keeps one character.
fn rename_with(name: &str, pattern: &str) -> String {
    if !winpath::has_wildcard(pattern) {
        return pattern.to_string();
    }
    let (stem, ext) = winpath::split_ext(name);
    let (pstem, pext) = winpath::split_ext(pattern);
    let apply = |orig: &str, pat: &str| -> String {
        let mut out = String::new();
        let mut o = orig.chars();
        for c in pat.chars() {
            match c {
                '*' => {
                    out.extend(o.by_ref());
                }
                '?' => {
                    if let Some(x) = o.next() {
                        out.push(x);
                    }
                }
                c => {
                    out.push(c);
                    o.next();
                }
            }
        }
        out
    };
    let new_stem = apply(stem, pstem);
    let new_ext = apply(ext.trim_start_matches('.'), pext.trim_start_matches('.'));
    if new_ext.is_empty() { new_stem } else { format!("{new_stem}.{new_ext}") }
}

/// The associations cmd itself relies on, present on every Windows installation.
pub(crate) fn seed_associations<H: Host>(me: &mut Interpreter<H>) {
    for (ext, file_type) in [(".bat", "batfile"), (".cmd", "cmdfile"), (".com", "comfile"), (".exe", "exefile")] {
        me.associations.insert(ext.to_string(), (ext.to_string(), file_type.to_string()));
        me.file_types.insert(file_type.to_string(), (file_type.to_string(), "\"%1\" %*".to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ms_dos_dir_lines_as_recorded() {
        let at =
            |hour| crate::host::LocalTime { year: 2026, month: 12, day: 20, hour, minute: 13, ..Default::default() };
        let file = |name: &str, size, hour| {
            let info = crate::host::FileInfo { size, modified: Some(at(hour)), ..Default::default() };
            dos_dir_line(name, &info)
        };
        let folder = |name: &str| {
            let info = crate::host::FileInfo { is_dir: true, modified: Some(at(11)), ..Default::default() };
            dos_dir_line(name, &info)
        };
        // Lines from MS-DOS 6.22 in QEMU.
        assert_eq!(file("A.LOG", 10, 11), "A        LOG            10 12-20-26  11:13a");
        assert_eq!(file("D", 0, 11), "D                        0 12-20-26  11:13a");
        assert_eq!(folder("."), ".            <DIR>         12-20-26  11:13a");
        assert_eq!(folder(".."), "..           <DIR>         12-20-26  11:13a");
        assert_eq!(folder("ZDIR"), "ZDIR         <DIR>         12-20-26  11:13a");
        // Thousands separators and the afternoon as DIR's totals show them.
        assert_eq!(file("BIG.DAT", 1_234_567, 15), "BIG      DAT     1,234,567 12-20-26   3:13p");
        assert_eq!(file("M.TXT", 1, 0), "M        TXT             1 12-20-26  12:13a");
    }

    #[test]
    fn fcb_spelling_widens_stars() {
        assert_eq!(fcb_spelling("nosuch*.txt"), "NOSUCH??.TXT");
        assert_eq!(fcb_spelling("sub\\*.t*"), "SUB\\????????.T??");
        assert_eq!(fcb_spelling("plain.txt"), "PLAIN.TXT");
    }

    #[test]
    fn rename_patterns() {
        assert_eq!(rename_with("a.txt", "*.bak"), "a.bak");
        assert_eq!(rename_with("report.txt", "new.txt"), "new.txt");
        assert_eq!(rename_with("file1.log", "????2.*"), "file2.log");
    }

    #[test]
    fn quoted_assignment_ignores_text_after_the_last_quote() {
        assert_eq!(unquote_assignment("\"y=q\"rest"), "y=q");
        assert_eq!(unquote_assignment("\"a=\"b\" c"), "a=\"b");
        assert_eq!(unquote_assignment("x=1"), "x=1");
    }

    #[test]
    fn attribute_filters() {
        let file = |hidden, readonly| crate::host::FileInfo { hidden, readonly, ..Default::default() };
        let none = AttributeFilter::from_switches(&[]);
        assert!(none.matches(&file(false, true)));
        assert!(!none.matches(&file(true, false)));
        let all = AttributeFilter::from_switches(&["A".into()]);
        assert!(all.matches(&file(true, false)));
        let not_ro = AttributeFilter::from_switches(&["A:-R-H-S".into()]);
        assert!(!not_ro.matches(&file(false, true)));
        assert!(not_ro.matches(&file(false, false)));
        assert!(AttributeFilter::from_switches(&["AH".into()]).matches(&file(true, false)));
    }

    #[test]
    fn copy_modes_follow_the_file_they_come_after() {
        let ops = copy_operands("a.bin /a o6.bin").unwrap();
        assert_eq!(ops[0][0].mode, Some(CopyMode::Ascii));
        assert_eq!(ops[1][0].mode, Some(CopyMode::Ascii));
        let ops = copy_operands("/a a.bin o7.bin /b").unwrap();
        assert_eq!((ops[0][0].mode, ops[1][0].mode), (Some(CopyMode::Ascii), Some(CopyMode::Binary)));
        let ops = copy_operands("/b a.bin+c.bin o9.bin /a").unwrap();
        assert_eq!(ops[0].iter().map(|o| o.mode).collect::<Vec<_>>(), vec![Some(CopyMode::Binary); 2]);
        assert_eq!(ops[1][0].mode, Some(CopyMode::Ascii));
        let ops = copy_operands("a + b c").unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].len(), 2);
        assert_eq!(copy_operands("/a a /b c d").unwrap().len(), 3);
    }

    #[test]
    fn thousands_grouping() {
        assert_eq!(grouped(1234567), "1,234,567");
        assert_eq!(grouped(12), "12");
    }
}
