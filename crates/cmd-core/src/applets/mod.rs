//! Windows and DOS console tools that batch files call as programs, but that Unix lacks or has
//! under the same name doing something else (`find`, `sort`, `timeout`, `hostname`, …). Called by
//! their Windows name, the applet runs instead of the Unix program; a real `.exe`, `.com`, `.bat`
//! or `.cmd` of that name found first still wins. Each belongs to the dialects whose system had it.

mod attrib;
mod certutil;
mod choice;
mod console;
mod deltree;
mod drives;
mod fc;
mod forfiles;
mod format;
mod mem;
mod net;
mod nslookup;
mod ping;
mod reg;
mod replace;
mod resident;
mod robocopy;
mod sys;
mod taskkill;
mod tasklist;
mod tree;
mod xcopy;

pub use console::expand_macro;
pub use resident::Residents;

use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Dialect, Flow, Interpreter, Io};
use crate::winpath;

/// An applet entry point.
pub type Applet<H> = fn(&mut Interpreter<H>, &str, &Io) -> Flow;

/// The applet called `name` (with or without `.exe`/`.com`) in a dialect, if there is one.
pub fn lookup<H: Host>(name: &str, dialect: Dialect) -> Option<Applet<H>> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").or_else(|| lower.strip_suffix(".com")).unwrap_or(&lower);
    let both: Option<Applet<H>> = match stem {
        "find" => Some(find),
        "sort" => Some(sort),
        "more" => Some(more),
        "choice" => Some(choice::choice),
        "xcopy" => Some(xcopy::xcopy),
        "subst" => Some(drives::subst),
        "label" => Some(drives::label),
        "attrib" => Some(attrib::attrib),
        "tree" => Some(tree::tree),
        "fc" => Some(fc::fc),
        "format" => Some(format::format),
        "sys" => Some(sys::sys),
        "mode" => Some(console::mode),
        "doskey" => Some(console::doskey),
        "replace" => Some(replace::replace),
        "help" => Some(help),
        _ => None,
    };
    both.or(match dialect {
        Dialect::Command => match stem {
            "mem" => Some(mem::mem),
            "join" => Some(drives::join),
            "deltree" => Some(deltree::deltree),
            "lh" | "loadhigh" => Some(loadhigh),
            "share" => Some(resident::share),
            "nlsfunc" => Some(resident::nlsfunc),
            "keyb" => Some(resident::keyb),
            "append" => Some(resident::append),
            "smartdrv" => Some(resident::smartdrv),
            "mscdex" => Some(resident::mscdex),
            _ => None,
        },
        Dialect::Cmd => match stem {
            "findstr" => Some(findstr),
            "where" => Some(where_),
            "timeout" => Some(timeout),
            "robocopy" => Some(robocopy::robocopy),
            "tasklist" => Some(tasklist::tasklist),
            "ping" => Some(ping::ping),
            "mountvol" => Some(drives::mountvol),
            "hostname" => Some(net::hostname),
            "whoami" => Some(net::whoami),
            "ipconfig" => Some(net::ipconfig),
            "netstat" => Some(net::netstat),
            "route" => Some(net::route),
            "nslookup" => Some(nslookup::nslookup),
            "taskkill" => Some(taskkill::taskkill),
            "forfiles" => Some(forfiles::forfiles),
            "clip" => Some(console::clip),
            "setx" => Some(reg::setx),
            "reg" => Some(reg::reg),
            "certutil" => Some(certutil::certutil),
            _ => None,
        },
    })
}

/// `HELP [command]`: the list of commands, or the usage of one.
fn help<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let Some(name) = args.first() else {
        let (dialect, ext) = (me.dialect, me.extensions);
        let index =
            crate::help::index(dialect, |n| crate::builtins::is_builtin(n, ext) || lookup::<H>(n, dialect).is_some());
        for line in index.lines() {
            me.outln(io, line);
        }
        // help.exe ends with 1 after a usage, and 0 after it declined a name.
        return done(me, 1);
    };
    let known = crate::builtins::is_builtin(name, me.extensions) || lookup::<H>(name, me.dialect).is_some();
    if known && let Some(text) = crate::help::text(name, me.dialect) {
        for line in text.lines() {
            me.outln(io, line);
        }
        return done(me, 1);
    }
    me.outln(io, &format!("This command is not supported by the help utility.  Try \"{name} /?\"."));
    done(me, 0)
}

/// `LH [/L:…] [/S] program args`: runs the program; there is no upper memory to load it into.
fn loadhigh<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut text = rest.trim_start();
    while text.starts_with('/') {
        text = text.find(char::is_whitespace).map_or("", |i| text[i..].trim_start());
    }
    let ext = me.extensions;
    let (name, args) = crate::parse::split_command(text, |n| crate::builtins::is_builtin(n, ext));
    if name.is_empty() {
        return done(me, 0);
    }
    me.run_command(name, args, io, false)
}

pub use drives::{dos_volume_lines, volume_lines};

/// Asks a `[yn]` question: a key at the console, the first character of a line otherwise. The
/// answer is echoed. The end of input answers no.
pub(crate) fn ask_yes_no<H: Host>(me: &mut Interpreter<H>, io: &Io, question: &str) -> bool {
    loop {
        me.out(io, question);
        let answer = if matches!(io.stdin, crate::host::Source::Console) {
            match me.host.console_read_key(None) {
                crate::host::Key::Pressed(c) => Some(c),
                _ => None,
            }
        } else {
            me.read_line(io).map(|l| l.trim().chars().next().unwrap_or(' '))
        };
        let Some(c) = answer else {
            me.outln(io, "");
            return false;
        };
        me.outln(io, &c.to_string());
        match c.to_ascii_lowercase() {
            'y' => return true,
            'n' => return false,
            _ => {}
        }
    }
}

pub(crate) fn done<H: Host>(me: &mut Interpreter<H>, code: i32) -> Flow {
    me.errorlevel = code;
    me.last_code = code;
    Flow::Next
}

/// One input of a filter: a named file, read whole, or stdin, read line by line as it arrives
/// when it is a pipe or the console.
struct Input {
    name: Option<String>,
    lines: Option<std::vec::IntoIter<String>>,
}

impl Input {
    fn of_text(name: Option<String>, text: &str) -> Self {
        Self { name, lines: Some(text.lines().map(str::to_string).collect::<Vec<_>>().into_iter()) }
    }

    /// The next line; `None` at the end, or once the filter's own output has nowhere to go.
    fn next<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io) -> Option<String> {
        if me.output_closed() {
            return None;
        }
        match &mut self.lines {
            Some(lines) => lines.next(),
            None => me.read_line(io),
        }
    }
}

/// The inputs of a filter: the named files, or stdin.
fn inputs<H: Host>(me: &mut Interpreter<H>, files: &[String], io: &Io) -> Result<Vec<Input>, String> {
    if files.is_empty() {
        if me.stdin_streams(io) {
            return Ok(vec![Input { name: None, lines: None }]);
        }
        let text = me.read_all(io);
        return Ok(vec![Input::of_text(None, &text)]);
    }
    let mut out = Vec::new();
    for f in files {
        let path = me.resolve_for_reading(f);
        match me.host.read_file(&path) {
            Ok(data) => out.push(Input::of_text(Some(f.to_uppercase()), &crate::interp::decode(&data))),
            Err(_) => return Err(f.clone()),
        }
    }
    Ok(out)
}

/// `FIND [/V] [/C] [/N] [/I] "string" [files]`
fn find<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let (mut invert, mut count, mut number, mut ci) = (false, false, false, false);
    let mut needle = None;
    let mut files = Vec::new();
    for a in args {
        match a.to_uppercase().as_str() {
            "/V" => invert = true,
            "/C" => count = true,
            "/N" => number = true,
            "/I" => ci = true,
            _ if needle.is_none() => needle = Some(a),
            _ => files.push(a),
        }
    }
    let Some(needle) = needle else {
        me.errln(io, "FIND: Parameter format not correct");
        return done(me, 2);
    };
    let sources = match inputs(me, &files, io) {
        Ok(s) => s,
        Err(f) => {
            me.errln(io, &format!("File not found - {}", f.to_uppercase()));
            return done(me, 1);
        }
    };
    let needle_cmp = if ci { needle.to_lowercase() } else { needle.clone() };
    let mut any = false;
    for mut input in sources {
        if let (Some(n), false) = (&input.name, count) {
            me.outln(io, "");
            me.outln(io, &format!("---------- {n}"));
        }
        let mut hits = 0;
        let mut i = 0;
        while let Some(line) = input.next(me, io) {
            i += 1;
            let hay = if ci { line.to_lowercase() } else { line.clone() };
            // An empty string matches no line, which is why `FIND /V ""` passes every line.
            let hit = !needle_cmp.is_empty() && hay.contains(&needle_cmp);
            if hit != invert {
                hits += 1;
                if !count {
                    me.outln(io, &if number { format!("[{i}]{line}") } else { line });
                }
            }
        }
        any |= hits > 0;
        match (&input.name, count) {
            (Some(n), true) => me.outln(io, &format!("---------- {n}: {hits}")),
            (None, true) => me.outln(io, &hits.to_string()),
            _ => {}
        }
    }
    done(me, if any { 0 } else { 1 })
}

/// `FINDSTR [/I] [/V] [/L|/R] [/B] [/E] [/X] [/N] [/M] [/C:string] [strings] [files]`
fn findstr<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let (mut ci, mut invert, mut literal, mut begin, mut end, mut number, mut names_only) =
        (false, false, false, false, false, false, false);
    let mut patterns: Vec<String> = Vec::new();
    let mut words: Option<String> = None;
    let mut files = Vec::new();
    for a in args {
        if let Some(flags) = a.strip_prefix('/') {
            let upper = flags.to_uppercase();
            if upper.starts_with("C:") {
                patterns.push(flags[2..].to_string());
                continue;
            }
            for f in upper.chars() {
                match f {
                    'I' => ci = true,
                    'V' => invert = true,
                    'L' => literal = true,
                    'R' => literal = false,
                    'B' => begin = true,
                    'E' => end = true,
                    'X' => {
                        begin = true;
                        end = true
                    }
                    'N' => number = true,
                    'M' => names_only = true,
                    _ => {}
                }
            }
        } else if patterns.is_empty() && words.is_none() {
            words = Some(a);
        } else {
            files.push(a);
        }
    }
    if let Some(w) = words {
        patterns.extend(w.split(' ').filter(|s| !s.is_empty()).map(str::to_string));
    }
    if patterns.is_empty() {
        me.errln(io, "FINDSTR: Bad command line");
        return done(me, 2);
    }
    let sources = match inputs(me, &files, io) {
        Ok(s) => s,
        Err(f) => {
            me.errln(io, &format!("FINDSTR: Cannot open {f}"));
            return done(me, 1);
        }
    };
    let matcher = |line: &str| -> bool {
        patterns.iter().any(|p| {
            let (p, l) = if ci { (p.to_lowercase(), line.to_lowercase()) } else { (p.clone(), line.to_string()) };
            if literal {
                match (begin, end) {
                    (true, true) => l == p,
                    (true, false) => l.starts_with(&p),
                    (false, true) => l.ends_with(&p),
                    _ => l.contains(&p),
                }
            } else {
                let mut re = p.clone();
                if begin && !re.starts_with('^') {
                    re.insert(0, '^');
                }
                if end && !re.ends_with('$') {
                    re.push('$');
                }
                regex_search(&re, &l)
            }
        })
    };
    let many = sources.len() > 1;
    let mut any = false;
    for mut input in sources {
        let mut i = 0;
        while let Some(line) = input.next(me, io) {
            i += 1;
            if matcher(&line) == invert {
                continue;
            }
            any = true;
            if names_only {
                if let Some(n) = &input.name {
                    me.outln(io, n);
                }
                break;
            }
            let mut out = String::new();
            if many {
                out.push_str(&format!("{}:", input.name.as_deref().unwrap_or("")));
            }
            if number {
                out.push_str(&format!("{i}:"));
            }
            out.push_str(&line);
            me.outln(io, &out);
        }
    }
    done(me, if any { 0 } else { 1 })
}

/// FINDSTR's regular expressions: `.` `*` `^` `$` `[class]` `[^class]` `\<` `\>` and `\x`.
fn regex_search(re: &str, line: &str) -> bool {
    #[derive(Debug)]
    enum Atom {
        Char(char),
        Any,
        Class(Vec<(char, char)>, bool),
        WordStart,
        WordEnd,
    }
    let mut atoms: Vec<(Atom, bool)> = Vec::new();
    let c: Vec<char> = re.chars().collect();
    let anchored_start = c.first() == Some(&'^');
    let mut i = usize::from(anchored_start);
    let anchored_end = c.len() > i && c.last() == Some(&'$') && (c.len() < 2 || c[c.len() - 2] != '\\');
    let limit = if anchored_end { c.len() - 1 } else { c.len() };
    while i < limit {
        let atom = match c[i] {
            '.' => Atom::Any,
            '\\' if i + 1 < limit => {
                i += 1;
                match c[i] {
                    '<' => Atom::WordStart,
                    '>' => Atom::WordEnd,
                    x => Atom::Char(x),
                }
            }
            '[' => {
                let mut j = i + 1;
                let negate = c.get(j) == Some(&'^');
                if negate {
                    j += 1;
                }
                let mut ranges = Vec::new();
                while j < limit && c[j] != ']' {
                    if j + 2 < limit && c[j + 1] == '-' && c[j + 2] != ']' {
                        ranges.push((c[j], c[j + 2]));
                        j += 3;
                    } else {
                        ranges.push((c[j], c[j]));
                        j += 1;
                    }
                }
                i = j;
                Atom::Class(ranges, negate)
            }
            x => Atom::Char(x),
        };
        i += 1;
        let star = i < limit && c[i] == '*';
        if star {
            i += 1;
        }
        atoms.push((atom, star));
    }
    let l: Vec<char> = line.chars().collect();
    let is_word = |ch: Option<&char>| ch.is_some_and(|c| c.is_alphanumeric() || *c == '_');
    fn one(a: &Atom, ch: char) -> bool {
        match a {
            Atom::Char(x) => *x == ch,
            Atom::Any => true,
            Atom::Class(r, neg) => r.iter().any(|(lo, hi)| (*lo..=*hi).contains(&ch)) != *neg,
            _ => false,
        }
    }
    fn go(atoms: &[(Atom, bool)], l: &[char], pos: usize, end: bool, is_word: &dyn Fn(Option<&char>) -> bool) -> bool {
        let Some(((atom, star), rest)) = atoms.split_first() else {
            return !end || pos == l.len();
        };
        match atom {
            Atom::WordStart => {
                return !is_word(pos.checked_sub(1).and_then(|p| l.get(p)))
                    && is_word(l.get(pos))
                    && go(rest, l, pos, end, is_word);
            }
            Atom::WordEnd => {
                return is_word(pos.checked_sub(1).and_then(|p| l.get(p)))
                    && !is_word(l.get(pos))
                    && go(rest, l, pos, end, is_word);
            }
            _ => {}
        }
        if *star {
            let mut n = 0;
            while pos + n < l.len() && one(atom, l[pos + n]) {
                n += 1;
            }
            (0..=n).rev().any(|k| go(rest, l, pos + k, end, is_word))
        } else {
            pos < l.len() && one(atom, l[pos]) && go(rest, l, pos + 1, end, is_word)
        }
    }
    let starts: Vec<usize> = if anchored_start { vec![0] } else { (0..=l.len()).collect() };
    starts.into_iter().any(|s| go(&atoms, &l, s, anchored_end, &is_word))
}

/// `SORT [/R] [file]`: case-insensitive.
fn sort<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let reverse = args.iter().any(|a| a.eq_ignore_ascii_case("/r"));
    let files: Vec<String> = args.into_iter().filter(|a| !a.starts_with('/')).collect();
    let sources = match inputs(me, &files, io) {
        Ok(s) => s,
        Err(_) => {
            me.errln(io, "The system cannot find the file specified.");
            return done(me, 1);
        }
    };
    let mut all: Vec<String> = Vec::new();
    for mut input in sources {
        while let Some(line) = input.next(me, io) {
            all.push(line);
        }
    }
    all.sort_by_key(|l| l.to_lowercase());
    if reverse {
        all.reverse();
    }
    for l in all {
        me.outln(io, &l);
    }
    done(me, 0)
}

/// `MORE [files]`: passes the text through (no paging when not interactive). MS-DOS 6.22's MORE
/// reads standard input only and starts with an empty line (recorded).
fn more<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    if me.dialect == Dialect::Command {
        if !split_program_args(rest).is_empty() {
            me.errln(io, "Too many arguments in command line");
            return done(me, 1);
        }
        me.outln(io, "");
    }
    let files: Vec<String> = split_program_args(rest).into_iter().filter(|a| !a.starts_with('/')).collect();
    let mut pager = match (&io.stdout, me.host.is_interactive(), me.host.console_size()) {
        (crate::host::Sink::Console, true, Some((columns, rows))) => Some(Pager::new(columns, rows)),
        _ => None,
    };
    match inputs(me, &files, io) {
        Ok(sources) => {
            'files: for mut input in sources {
                while let Some(line) = input.next(me, io) {
                    let Some(p) = pager.as_mut() else {
                        me.outln(io, &line);
                        continue;
                    };
                    if p.skip > 0 {
                        p.skip -= 1;
                        p.line += 1;
                        continue;
                    }
                    let rows = p.rows_of(&line);
                    if p.used > 0 && p.used + rows > p.budget {
                        match ask_more(me, io, p) {
                            Answer::Go => {}
                            Answer::NextFile => continue 'files,
                            Answer::Quit => break 'files,
                            Answer::Free => pager = None,
                        }
                        if let Some(p) = pager.as_mut()
                            && p.skip > 0
                        {
                            p.skip -= 1;
                            p.line += 1;
                            continue;
                        }
                    }
                    if let Some(p) = pager.as_mut() {
                        p.used += rows;
                        p.line += 1;
                    }
                    me.outln(io, &line);
                }
            }
            done(me, 0)
        }
        Err(f) => {
            me.errln(io, &format!("Cannot access file {}", me.abs(&f)));
            done(me, 1)
        }
    }
}

/// Where MORE stands on the console: what the screen holds since the last prompt.
struct Pager {
    width: usize,
    /// Rows a screenful holds: the console height less the prompt's row.
    page: usize,
    /// Rows allowed before the next prompt.
    budget: usize,
    used: usize,
    /// Lines to drop before output goes on (`S n`).
    skip: usize,
    /// Lines read so far (`=`).
    line: usize,
}

impl Pager {
    fn new(columns: u16, rows: u16) -> Self {
        let page = usize::from(rows).saturating_sub(1).max(1);
        Self { width: usize::from(columns).max(1), page, budget: page, used: 0, skip: 0, line: 0 }
    }

    /// The console rows a line takes: a line longer than the width wraps onto several.
    fn rows_of(&self, line: &str) -> usize {
        line.chars().count().div_ceil(self.width).max(1)
    }
}

enum Answer {
    Go,
    NextFile,
    Quit,
    /// The console has no more keys: the rest goes out unpaged.
    Free,
}

/// Shows the prompt, waits for a key and erases the prompt again.
fn ask_more<H: Host>(me: &mut Interpreter<H>, io: &Io, p: &mut Pager) -> Answer {
    use crate::host::Key;
    let mut prompt = "-- More --".to_string();
    loop {
        me.out(io, &prompt);
        let key = me.host.console_read_key(None);
        let erase = format!("\r{}\r", " ".repeat(prompt.chars().count()));
        let key = match key {
            Key::Pressed(c) => c,
            Key::TimedOut => continue,
            Key::End => {
                me.out(io, &erase);
                return Answer::Free;
            }
        };
        match key.to_ascii_uppercase() {
            ' ' => {
                me.out(io, &erase);
                (p.used, p.budget) = (0, p.page);
                return Answer::Go;
            }
            '\r' | '\n' => {
                me.out(io, &erase);
                (p.used, p.budget) = (0, 1);
                return Answer::Go;
            }
            'Q' => {
                me.out(io, &erase);
                return Answer::Quit;
            }
            'F' => {
                me.out(io, &erase);
                (p.used, p.budget) = (0, p.page);
                return Answer::NextFile;
            }
            '=' => {
                me.out(io, &erase);
                prompt = format!("-- More [Line: {}] --", p.line);
            }
            'P' | 'S' => {
                me.out(io, &erase);
                me.out(io, "Lines: ");
                let n = read_number(me, io);
                me.out(io, &format!("\r{}\r", " ".repeat("Lines: ".len() + n.to_string().len())));
                if key.eq_ignore_ascii_case(&'P') {
                    (p.used, p.budget) = (0, n.max(1));
                } else {
                    (p.used, p.budget, p.skip) = (0, p.page, n);
                }
                return Answer::Go;
            }
            _ => me.out(io, &erase),
        }
    }
}

/// Digits typed at MORE's `Lines:` prompt, up to Enter.
fn read_number<H: Host>(me: &mut Interpreter<H>, io: &Io) -> usize {
    let mut n = 0usize;
    loop {
        match me.host.console_read_key(None) {
            crate::host::Key::Pressed(c) if c.is_ascii_digit() => {
                me.out(io, &c.to_string());
                n = n.saturating_mul(10).saturating_add(c as usize - '0' as usize);
            }
            crate::host::Key::Pressed('\r' | '\n') | crate::host::Key::End => return n,
            _ => {}
        }
    }
}

/// `WHERE name...`: every match on the current directory and PATH.
fn where_<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let names: Vec<String> = split_program_args(rest).into_iter().filter(|a| !a.starts_with('/')).collect();
    let pathext = me.env.get("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD").to_string();
    let mut dirs = vec![me.cwd().to_string()];
    dirs.extend(me.env.get("PATH").unwrap_or("").split(';').filter(|d| !d.is_empty()).map(|d| me.abs(d)));
    let mut found = false;
    for name in names {
        for d in &dirs {
            let mut candidates: Vec<String> = me.matching(d, &name, Some(false));
            if !winpath::has_wildcard(&name) && winpath::split_ext(&name).1.is_empty() {
                for e in pathext.split(';').filter(|e| !e.is_empty()) {
                    candidates.extend(me.matching(d, &format!("{name}{e}"), Some(false)));
                }
            }
            candidates.dedup();
            for c in candidates {
                found = true;
                let p = winpath::join(d, &c);
                me.outln(io, &p);
            }
        }
    }
    if !found {
        me.errln(io, "INFO: Could not find files for the given pattern(s).");
    }
    done(me, if found { 0 } else { 1 })
}

/// `TIMEOUT [/T] seconds [/NOBREAK]` (spec §6): counts down once per second, rewriting the number in
/// place; a key ends the wait unless `/NOBREAK`; `-1` waits for a key. Standard input must be the
/// console.
fn timeout<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let mut seconds: Option<i64> = None;
    let mut nobreak = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let upper = a.to_uppercase();
        if upper == "/T" {
            seconds = it.next().and_then(|s| s.parse().ok());
        } else if let Some(v) = upper.strip_prefix("/T:") {
            seconds = v.parse().ok();
        } else if upper == "/NOBREAK" {
            nobreak = true;
        } else if !upper.starts_with('/') {
            seconds = a.parse().ok();
        }
    }
    let Some(seconds) = seconds.filter(|s| (-1..=99999).contains(s)) else {
        me.errln(io, "ERROR: Invalid syntax. Default option is not allowed more than '1' time(s).");
        me.errln(io, "Type \"TIMEOUT /?\" for usage.");
        return done(me, 1);
    };
    if !matches!(io.stdin, crate::host::Source::Console) || !me.host.is_interactive() {
        me.errln(io, "ERROR: Input redirection is not supported, exiting the process immediately.");
        return done(me, 1);
    }
    me.outln(io, "");
    if seconds < 0 {
        me.out(io, "Press any key to continue ...");
        while matches!(me.host.console_read_key(None), crate::host::Key::TimedOut) {}
        me.outln(io, "");
        return done(me, 0);
    }
    let quit = if nobreak { "press CTRL+C to quit ..." } else { "press a key to continue ..." };
    let width = seconds.to_string().len();
    me.out(io, &format!("Waiting for {seconds} seconds, {quit}"));
    // The number sits before ", press": rewrite it in place, right-aligned in its first width.
    let tail = format!(" seconds, {quit}").chars().count();
    for left in (0..seconds).rev() {
        if nobreak {
            me.host.sleep(1000);
        } else {
            match me.host.console_read_key(Some(1000)) {
                crate::host::Key::Pressed(_) => break,
                crate::host::Key::TimedOut => {}
                crate::host::Key::End => me.host.sleep(1000),
            }
        }
        let back = "\u{8}".repeat(tail + width);
        me.out(io, &format!("{back}{left:>width$} seconds, {quit}"));
    }
    me.outln(io, "");
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::regex_search;

    #[test]
    fn findstr_regular_expressions() {
        assert!(regex_search("al.ha", "alpha"));
        assert!(regex_search("^a", "abc"));
        assert!(!regex_search("^b", "abc"));
        assert!(regex_search("c$", "abc"));
        assert!(regex_search("[0-9][0-9]*x", "id 42x"));
        assert!(!regex_search("[^a-z]", "abc"));
        assert!(regex_search("\\<word\\>", "a word here"));
        assert!(!regex_search("\\<word\\>", "swordfish"));
        assert!(regex_search("a\\.b", "a.b"));
        assert!(!regex_search("a\\.b", "axb"));
        assert!(regex_search("^$", ""));
    }
}
