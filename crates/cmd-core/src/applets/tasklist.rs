//! `TASKLIST [/V | /SVC | /M [module]] [/FO TABLE|LIST|CSV] [/NH] [/FI "filter"]...`: the host's
//! processes in Windows' layout (spec §7), the texts and column widths recorded from tasklist.exe.

use super::done;
use crate::argv::split_program_args;
use crate::builtins::grouped;
use crate::host::{Host, ProcessInfo, SessionKind};
use crate::interp::{Flow, Interpreter, Io};

/// What a value the host cannot tell shows as.
const UNKNOWN: &str = "N/A";
/// The width of the `Services` and `Modules` columns.
const NAMES_WIDTH: usize = 44;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Format {
    #[default]
    Table,
    List,
    Csv,
}

/// Which columns are shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Standard,
    /// `/V`
    Verbose,
    /// `/SVC`
    Services,
    /// `/M`, with the pattern the modules have to match.
    Modules(Option<String>),
}

/// How a filter compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Comparison {
    Equal,
    NotEqual,
    Greater,
    Less,
    GreaterOrEqual,
    LessOrEqual,
}

impl Comparison {
    fn parse(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "eq" => Comparison::Equal,
            "ne" => Comparison::NotEqual,
            "gt" => Comparison::Greater,
            "lt" => Comparison::Less,
            "ge" => Comparison::GreaterOrEqual,
            "le" => Comparison::LessOrEqual,
            _ => return None,
        })
    }

    /// Whether `own` stands in this relation to the number asked for.
    fn holds(self, own: u64, asked: u64) -> bool {
        match self {
            Comparison::Equal => own == asked,
            Comparison::NotEqual => own != asked,
            Comparison::Greater => own > asked,
            Comparison::Less => own < asked,
            Comparison::GreaterOrEqual => own >= asked,
            Comparison::LessOrEqual => own <= asked,
        }
    }
}

/// A property filters compare as a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Number {
    Pid,
    Session,
    MemoryKib,
    CpuSeconds,
}

/// A property filters compare as text, equal or not equal; a trailing `*` matches a prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Text {
    ImageName,
    SessionName,
    Status,
    UserName,
    WindowTitle,
    Services,
    Modules,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Filter {
    Number { property: Number, comparison: Comparison, value: u64 },
    Text { property: Text, equal: bool, value: String },
}

/// `hh:mm:ss` in seconds.
fn parse_cpu_time(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match parts.as_slice() {
        [hours, minutes, seconds] if *minutes < 60 && *seconds < 60 => Some(hours * 3600 + minutes * 60 + seconds),
        _ => None,
    }
}

impl Filter {
    /// `property comparison value`; `None` when tasklist does not recognize it.
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (property, rest) = text.split_once(char::is_whitespace)?;
        let (comparison, value) = rest.trim_start().split_once(char::is_whitespace)?;
        let comparison = Comparison::parse(comparison)?;
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let number = |property, value| Some(Filter::Number { property, comparison, value });
        let property = match property.to_ascii_uppercase().as_str() {
            "PID" => return number(Number::Pid, value.parse().ok()?),
            "SESSION" => return number(Number::Session, value.parse().ok()?),
            "MEMUSAGE" => return number(Number::MemoryKib, value.parse().ok()?),
            "CPUTIME" => return number(Number::CpuSeconds, parse_cpu_time(value)?),
            "IMAGENAME" => Text::ImageName,
            "SESSIONNAME" => Text::SessionName,
            "STATUS" => Text::Status,
            "USERNAME" => Text::UserName,
            "WINDOWTITLE" => Text::WindowTitle,
            "SERVICES" => Text::Services,
            "MODULES" => Text::Modules,
            _ => return None,
        };
        let equal = match comparison {
            Comparison::Equal => true,
            Comparison::NotEqual => false,
            _ => return None,
        };
        let known = ["running", "not responding", "unknown"];
        if property == Text::Status && !known.iter().any(|k| k.eq_ignore_ascii_case(value)) {
            return None;
        }
        Some(Filter::Text { property, equal, value: value.to_string() })
    }

    /// Whether a process passes; `modules` are its loaded modules, asked for by [`Text::Modules`] only.
    fn accepts(&self, p: &ProcessInfo, modules: &[String]) -> bool {
        match self {
            Filter::Number { property, comparison, value } => {
                let own = match property {
                    Number::Pid => u64::from(p.pid),
                    Number::Session => u64::from(p.session),
                    Number::MemoryKib => p.memory_kib,
                    Number::CpuSeconds => p.cpu_seconds,
                };
                comparison.holds(own, *value)
            }
            Filter::Text { property, equal, value } => {
                let found = match property {
                    Text::ImageName => names_image(value, &p.name),
                    Text::SessionName => names(value, &session_name(p)),
                    Text::Status => names(value, status(p)),
                    // With the computer's name before it or without.
                    Text::UserName => {
                        let user = value.rsplit('\\').next().unwrap_or(value);
                        p.user.as_deref().is_some_and(|u| names(user, u))
                    }
                    // No process here has either, and the N/A shown for it is not a value to match.
                    Text::WindowTitle | Text::Services => false,
                    Text::Modules => modules.iter().any(|m| names(value, m)),
                };
                found == *equal
            }
        }
    }

    fn asks_for_modules(&self) -> bool {
        matches!(self, Filter::Text { property: Text::Modules, .. })
    }
}

/// Whether `pattern` names `text`, in any case; a trailing `*` matches any rest.
fn names(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.to_lowercase(), text.to_lowercase());
    match pattern.strip_suffix('*') {
        Some(prefix) => text.starts_with(prefix),
        None => text == pattern,
    }
}

/// Whether `pattern` names a process, which has no `.exe` here: with or without it (spec §7).
fn names_image(pattern: &str, process: &str) -> bool {
    let bare = pattern
        .len()
        .checked_sub(4)
        .filter(|&at| pattern.get(at..).is_some_and(|end| end.eq_ignore_ascii_case(".exe")));
    names(pattern, process)
        || names(pattern, &format!("{process}.exe"))
        || bare.is_some_and(|at| names(&pattern[..at], process))
}

fn session_name(p: &ProcessInfo) -> String {
    match p.session_kind {
        SessionKind::Services => "Services".to_string(),
        SessionKind::Console => "Console".to_string(),
        SessionKind::Remote => format!("RDP-Tcp#{}", p.session),
    }
}

fn status(p: &ProcessInfo) -> &'static str {
    if p.running { "Running" } else { "Unknown" }
}

/// A column: its title, width, and whether it is aligned to the right.
struct Column {
    title: &'static str,
    width: usize,
    right: bool,
}

const fn left(title: &'static str, width: usize) -> Column {
    Column { title, width, right: false }
}

const fn right(title: &'static str, width: usize) -> Column {
    Column { title, width, right: true }
}

impl Column {
    /// `text` cut and padded to the column.
    fn cell(&self, text: &str) -> String {
        let width = self.width;
        let text: String = text.chars().take(width).collect();
        if self.right { format!("{text:>width$}") } else { format!("{text:<width$}") }
    }
}

/// A field's value: one text, or the names `/SVC` and `/M` list.
enum Value {
    One(String),
    Names(Vec<String>),
}

impl View {
    fn columns(&self) -> Vec<Column> {
        let mut columns = vec![left("Image Name", 25), right("PID", 8)];
        match self {
            View::Services => columns.push(left("Services", NAMES_WIDTH)),
            View::Modules(_) => columns.push(left("Modules", NAMES_WIDTH)),
            View::Standard | View::Verbose => {
                columns.extend([left("Session Name", 16), right("Session#", 11), right("Mem Usage", 12)]);
            }
        }
        if *self == View::Verbose {
            columns.extend([
                left("Status", 15),
                left("User Name", 50),
                right("CPU Time", 12),
                left("Window Title", 72),
            ]);
        }
        columns
    }

    /// The values of a process, one for each column.
    fn row(&self, p: &ProcessInfo, modules: Vec<String>, computer: &str) -> Vec<Value> {
        let mut row = vec![Value::One(p.name.clone()), Value::One(p.pid.to_string())];
        match self {
            View::Services => row.push(Value::Names(Vec::new())),
            View::Modules(_) => row.push(Value::Names(modules)),
            View::Standard | View::Verbose => row.extend(
                [session_name(p), p.session.to_string(), format!("{} K", grouped(p.memory_kib))].map(Value::One),
            ),
        }
        if *self == View::Verbose {
            let user = p.user.as_ref().map_or_else(|| UNKNOWN.to_string(), |u| format!("{computer}\\{u}"));
            let s = p.cpu_seconds;
            let time = format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
            row.extend([status(p).to_string(), user, time, UNKNOWN.to_string()].map(Value::One));
        }
        row
    }
}

/// Names joined by `, ` in lines of at most `width` characters.
fn wrap(names: &[String], width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for (i, name) in names.iter().enumerate() {
        let comma = if i + 1 < names.len() { "," } else { "" };
        let needed = name.chars().count() + comma.len();
        let line = lines.last_mut().expect("starts with one line");
        if line.is_empty() {
            line.push_str(&format!("{name}{comma}"));
        } else if line.chars().count() + 1 + needed <= width {
            line.push_str(&format!(" {name}{comma}"));
        } else {
            lines.push(format!("{name}{comma}"));
        }
    }
    lines
}

fn table(columns: &[Column], rows: &[Vec<Value>], header: bool) -> Vec<String> {
    let join = |cells: Vec<String>| cells.join(" ");
    let mut out = vec![String::new()];
    if header {
        out.push(join(columns.iter().map(|c| c.cell(c.title)).collect()));
        out.push(join(columns.iter().map(|c| "=".repeat(c.width)).collect()));
    }
    for row in rows {
        let cells: Vec<Vec<String>> = columns
            .iter()
            .zip(row)
            .map(|(column, value)| match value {
                Value::One(text) => vec![text.clone()],
                Value::Names(names) if names.is_empty() => vec![UNKNOWN.to_string()],
                Value::Names(names) => wrap(names, column.width),
            })
            .collect();
        for line in 0..cells.iter().map(Vec::len).max().unwrap_or(0) {
            let cell = |(c, lines): (&Column, &Vec<String>)| c.cell(lines.get(line).map_or("", String::as_str));
            out.push(join(columns.iter().zip(&cells).map(cell).collect()));
        }
    }
    out
}

fn csv(columns: &[Column], rows: &[Vec<Value>], header: bool) -> Vec<String> {
    let join = |cells: Vec<String>| cells.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
    let mut out = Vec::new();
    if header {
        out.push(join(columns.iter().map(|c| c.title.to_string()).collect()));
    }
    out.extend(rows.iter().map(|row| {
        let text = |value: &Value| match value {
            Value::One(text) => text.clone(),
            Value::Names(names) if names.is_empty() => UNKNOWN.to_string(),
            Value::Names(names) => names.join(","),
        };
        join(row.iter().map(text).collect())
    }));
    out
}

fn list(columns: &[Column], rows: &[Vec<Value>]) -> Vec<String> {
    let mut out = Vec::new();
    for row in rows {
        out.push(String::new());
        for (column, value) in columns.iter().zip(row) {
            let title = format!("{}:", column.title);
            match value {
                Value::One(text) => out.push(format!("{title:<14}{text}")),
                Value::Names(names) if names.is_empty() => out.push(format!("{title:<14}{UNKNOWN}")),
                Value::Names(names) => {
                    for (i, name) in names.iter().enumerate() {
                        out.push(format!("{:<14}{name}", if i == 0 { title.as_str() } else { "" }));
                    }
                }
            }
        }
    }
    out
}

/// What the command line asks for.
#[derive(Debug, Default)]
struct Request {
    view: View,
    format: Format,
    no_header: bool,
    store_apps: bool,
    filters: Vec<Filter>,
}

/// What is wrong with a command line.
#[derive(Debug, PartialEq, Eq)]
enum Wrong {
    /// The text after `ERROR: `; the line pointing to the help follows it.
    Usage(String),
    Filter,
}

fn parse(args: Vec<String>) -> Result<Request, Wrong> {
    let syntax = |text: String| Wrong::Usage(format!("Invalid syntax. {text}"));
    let mut request = Request::default();
    let mut seen: Vec<String> = Vec::new();
    let (mut verbose, mut services, mut modules) = (false, false, None);
    let mut it = args.into_iter().peekable();
    while let Some(arg) = it.next() {
        let option = arg.to_ascii_uppercase();
        if option != "/FI" {
            if seen.contains(&option) {
                return Err(syntax(format!("'{arg}' option is not allowed more than '1' time(s).")));
            }
            seen.push(option.clone());
        }
        let missing = || syntax(format!("Value expected for '{arg}'."));
        match option.as_str() {
            "/V" => verbose = true,
            "/SVC" => services = true,
            "/M" => modules = Some(it.next_if(|next| !next.starts_with('/'))),
            "/APPS" => request.store_apps = true,
            "/NH" => request.no_header = true,
            "/FO" => {
                let value = it.next().ok_or_else(missing)?;
                request.format = match value.to_ascii_uppercase().as_str() {
                    "TABLE" => Format::Table,
                    "LIST" => Format::List,
                    "CSV" => Format::Csv,
                    _ => return Err(syntax(format!("'{value}' value is not allowed for '{arg}' option."))),
                };
            }
            "/FI" => {
                let value = it.next().ok_or_else(missing)?;
                request.filters.push(Filter::parse(&value).ok_or(Wrong::Filter)?);
            }
            _ => return Err(Wrong::Usage(format!("Invalid argument/option - '{arg}'."))),
        }
    }
    request.view = match (verbose, services, modules) {
        (false, false, None) => View::Standard,
        (true, false, None) => View::Verbose,
        (false, true, None) => View::Services,
        (false, false, Some(pattern)) => View::Modules(pattern),
        _ => return Err(syntax("/V, /M and /SVC options cannot be used together.".to_string())),
    };
    if request.no_header && request.format == Format::List {
        return Err(syntax("/NH option is allowed only for \"TABLE\" and \"CSV\" formats.".to_string()));
    }
    Ok(request)
}

pub(super) fn tasklist<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let request = match parse(split_program_args(rest)) {
        Ok(request) => request,
        Err(wrong) => {
            match wrong {
                Wrong::Usage(text) => {
                    me.errln(io, &format!("ERROR: {text}"));
                    me.errln(io, "Type \"TASKLIST /?\" for usage.");
                }
                Wrong::Filter => me.errln(io, "ERROR: The search filter cannot be recognized."),
            }
            return done(me, 1);
        }
    };
    let computer = me
        .env
        .get("COMPUTERNAME")
        .map(str::to_string)
        .or_else(|| me.host.network().map(|n| n.host_name))
        .unwrap_or_default();
    // Only Windows has Store apps, so /APPS finds none.
    let mut processes = if request.store_apps { Vec::new() } else { me.host.processes() };
    processes.sort_by_key(|p| p.pid);
    // The filters on modules come last: reading them is the slow part.
    let (by_modules, others): (Vec<&Filter>, Vec<&Filter>) = request.filters.iter().partition(|f| f.asks_for_modules());
    let mut rows = Vec::new();
    for p in processes.iter().filter(|p| others.iter().all(|f| f.accepts(p, &[]))) {
        let mut modules = Vec::new();
        if !by_modules.is_empty() || matches!(request.view, View::Modules(_)) {
            modules = me.host.process_modules(p.pid);
        }
        if !by_modules.iter().all(|f| f.accepts(p, &modules)) {
            continue;
        }
        if let View::Modules(Some(pattern)) = &request.view {
            modules.retain(|m| names(pattern, m));
            if modules.is_empty() {
                continue;
            }
        }
        rows.push(request.view.row(p, modules, &computer));
    }
    if rows.is_empty() {
        me.outln(io, "INFO: No tasks are running which match the specified criteria.");
        return done(me, 0);
    }
    let columns = request.view.columns();
    let lines = match request.format {
        Format::Table => table(&columns, &rows, !request.no_header),
        Format::Csv => csv(&columns, &rows, !request.no_header),
        Format::List => list(&columns, &rows),
    };
    for line in lines {
        me.outln(io, &line);
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(filter: &str, p: &ProcessInfo) -> bool {
        let modules = ["libc.so.6".to_string()];
        Filter::parse(filter).unwrap_or_else(|| panic!("{filter}")).accepts(p, &modules)
    }

    #[test]
    fn filters_compare_numbers_and_names() {
        let p = ProcessInfo {
            name: "bash".into(),
            pid: 42,
            memory_kib: 100_001,
            session_kind: SessionKind::Remote,
            session: 4711,
            running: true,
            user: Some("alice".into()),
            cpu_seconds: 3_661,
            ..ProcessInfo::default()
        };
        for yes in [
            "PID eq 42",
            "pid ge 42",
            "memusage gt 100000",
            "session ne 0",
            "cputime gt 1:01:00",
            "cputime le 01:01:01",
            "imagename eq bash.exe",
            "imagename eq BA*",
            "sessionname eq rdp-tcp#*",
            "status eq running",
            "status ne not responding",
            "username eq alice",
            "username eq box\\ALICE",
            "windowtitle ne x",
            "services ne x",
            "modules eq libc*",
        ] {
            assert!(passes(yes, &p), "{yes}");
        }
        for no in ["pid lt 42", "imagename eq ash", "username ne alice", "windowtitle eq N/A", "modules eq nope"] {
            assert!(!passes(no, &p), "{no}");
        }
        assert!(passes("username ne alice", &ProcessInfo::default()), "an unknown user is not alice");
    }

    #[test]
    fn what_tasklist_does_not_recognize_as_a_filter() {
        for bad in [
            "",
            "imagename",
            "imagename eq",
            "imagename gt cmd",
            "bogus eq 1",
            "pid eq x",
            "cputime gt 10",
            "cputime gt 00:99:00",
            "status eq bogus",
            "status gt running",
        ] {
            assert_eq!(Filter::parse(bad), None, "{bad}");
        }
    }

    // Recorded from tasklist.exe /M and /SVC.
    #[test]
    fn names_wrap_as_in_the_recording() {
        let names = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(
            wrap(&names("ntdll.dll KERNEL32.DLL KERNELBASE.dll ucrtbase.dll cmdext.dll msvcrt.dll ADVAPI32.dll"), 44),
            ["ntdll.dll, KERNEL32.DLL, KERNELBASE.dll,", "ucrtbase.dll, cmdext.dll, msvcrt.dll,", "ADVAPI32.dll"]
        );
        assert_eq!(
            wrap(&names("BrokerInfrastructure DcomLaunch PlugPlay Power SystemEventsBroker"), 44),
            ["BrokerInfrastructure, DcomLaunch, PlugPlay,", "Power, SystemEventsBroker"]
        );
    }
}
