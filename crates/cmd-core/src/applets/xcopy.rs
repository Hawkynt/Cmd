//! `XCOPY source [destination] [/A | /M] [/D[:m-d-y]] [/U] [/EXCLUDE:list[+list]…] [/S] [/E] [/T] [/I]
//! [/Q] [/F] [/L] [/P] [/W] [/Y | /-Y] [/C] [/H] [/R] [/K]`: texts, order and ERRORLEVELs recorded
//! from Windows' `xcopy.exe` (spec §7).

use super::done;
use crate::argv::split_program_args;
use crate::host::{Attributes, FileInfo, Host, Key, LocalTime, Source};
use crate::interp::{Flow, Interpreter, Io, decode};
use crate::winpath;

/// A calendar day; ordered by time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Date {
    year: i32,
    month: u32,
    day: u32,
}

impl Date {
    /// `m-d-y` or `m/d/y`, the year with two or four digits; `None` when there is no such day.
    fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split(['-', '/']).collect();
        let &[month, day, year] = parts.as_slice() else { return None };
        if parts.iter().any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let (month, day, year): (u32, u32, i32) = (month.parse().ok()?, day.parse().ok()?, year.parse().ok()?);
        let year = match year {
            0..80 => year + 2000,
            80..100 => year + 1900,
            _ => year,
        };
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        (1..=days).contains(&day).then_some(Self { year, month, day })
    }

    fn of(time: &LocalTime) -> Self {
        Self { year: time.year, month: time.month, day: time.day }
    }
}

/// `/D`: which files are new enough.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Since {
    /// `/D`: newer than the destination's file, or missing there.
    Destination,
    /// `/D:m-d-y`: changed on or after that day.
    Day(Date),
}

/// `/A` and `/M`: only files whose archive attribute is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Archive {
    /// `/A` leaves the attribute.
    Keep,
    /// `/M` clears it at the source.
    Clear,
}

#[derive(Default)]
struct Options {
    subdirs: bool,
    empty_dirs: bool,
    assume_dir: bool,
    quiet: bool,
    full: bool,
    list: bool,
    /// `Some(true)`: overwrite without asking.
    overwrite: Option<bool>,
    keep_going: bool,
    hidden: bool,
    tree_only: bool,
    since: Option<Since>,
    archive: Option<Archive>,
    /// `/U`: only files the destination has.
    existing: bool,
    /// `/R`: overwrite read-only files.
    read_only: bool,
    /// `/K`: the copy keeps the read-only attribute.
    keep_attributes: bool,
    /// `/P`: ask for each file.
    prompt: bool,
    /// `/W`: wait for a key first.
    wait: bool,
    /// `/EXCLUDE:`: the list files as written.
    exclude_lists: Vec<String>,
    /// The strings of those files, lower case.
    excluded: Vec<String>,
}

impl Options {
    /// Takes an argument that starts with `/`, which may hold several switches (`/D/Y`). The error
    /// is the message to print.
    fn parse(&mut self, arg: &str) -> Result<(), String> {
        let mut rest = arg;
        while let Some(text) = rest.strip_prefix('/') {
            // A date and a list of files run to the end of the argument: both may hold slashes.
            if let Some(date) = strip_prefix_ci(text, "D:") {
                if date.is_empty() {
                    return Err(format!("Invalid switch - /{text}"));
                }
                let date = Date::parse(date).ok_or_else(|| format!("Invalid parameter - /{text}"))?;
                self.since = Some(Since::Day(date));
                return Ok(());
            }
            if let Some(lists) = strip_prefix_ci(text, "EXCLUDE:") {
                self.exclude_lists.extend(lists.split('+').filter(|l| !l.is_empty()).map(str::to_string));
                return Ok(());
            }
            let end = text.find('/').unwrap_or(text.len());
            let switch = &text[..end];
            if !switch.is_empty() && !self.apply(&switch.to_ascii_uppercase()) {
                let first = switch.chars().next().unwrap_or(' ');
                let whole = switch.contains(':') || matches!(first, 'd' | 'D' | '-');
                let shown = if whole { switch.to_string() } else { first.to_string() };
                let kind = if matches!(first, 's' | 'S' | 'e' | 'E') { "parameter" } else { "switch" };
                return Err(format!("Invalid {kind} - /{shown}"));
            }
            rest = &text[end..];
        }
        Ok(())
    }

    fn apply(&mut self, switch: &str) -> bool {
        match switch {
            "A" => self.archive = self.archive.or(Some(Archive::Keep)),
            "M" => self.archive = Some(Archive::Clear),
            "D" => self.since = self.since.or(Some(Since::Destination)),
            "U" => self.existing = true,
            "S" => self.subdirs = true,
            "E" => {
                self.subdirs = true;
                self.empty_dirs = true
            }
            "I" => self.assume_dir = true,
            "Q" => self.quiet = true,
            "F" => self.full = true,
            "L" => self.list = true,
            "P" => self.prompt = true,
            "W" => self.wait = true,
            "Y" => self.overwrite = Some(true),
            "-Y" => self.overwrite = Some(false),
            "C" => self.keep_going = true,
            "H" => self.hidden = true,
            "R" => self.read_only = true,
            "K" => self.keep_attributes = true,
            "T" => {
                self.subdirs = true;
                self.tree_only = true
            }
            // Accepted, without effect here: verification, restartable mode, buffering, short names,
            // ownership, links and network compression.
            "V" | "Z" | "J" | "N" | "O" | "X" | "B" | "G" | "COMPRESS" | "NOCLONE" | "SPARSE" => {}
            _ => return false,
        }
        true
    }

    /// `/EXCLUDE:`: the full path holds one of the strings.
    fn excludes(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        self.excluded.iter().any(|s| path.contains(s))
    }

    /// The switches that look at the source file and at the one it would replace.
    fn selects(&self, from: &str, source: &FileInfo, target: Option<&FileInfo>) -> bool {
        if (self.archive.is_some() && !source.archive) || (self.existing && target.is_none()) || self.excludes(from) {
            return false;
        }
        match (self.since, target) {
            (Some(Since::Day(day)), _) => source.modified.is_none_or(|t| Date::of(&t) >= day),
            (Some(Since::Destination), Some(target)) => {
                (source.modified, source.modified_nanos) > (target.modified, target.modified_nanos)
            }
            _ => true,
        }
    }
}

/// `text` without `prefix`, compared case-insensitively.
fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).map(|p| &text[p.len()..])
}

/// The strings of an `/EXCLUDE` list: one a line, blanks at its end and empty lines dropped.
fn exclusions(text: &str) -> impl Iterator<Item = String> {
    text.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(str::to_lowercase)
}

/// Files under `base` (relative paths, files of a directory before its subdirectories, names
/// sorted) and, when recursing, every subdirectory.
fn walk<H: Host>(
    me: &Interpreter<H>,
    base: &str,
    rel: &str,
    pattern: &str,
    o: &Options,
    files: &mut Vec<(String, FileInfo)>,
    dirs: &mut Vec<String>,
) {
    let dir = if rel.is_empty() { base.to_string() } else { winpath::join(base, rel) };
    let Ok(mut entries) = me.host.read_dir(&dir) else { return };
    entries.sort_by_key(|e| e.name.to_lowercase());
    let mut subdirs = Vec::new();
    for e in entries {
        if e.info.hidden && !o.hidden {
            continue;
        }
        let path = if rel.is_empty() { e.name.clone() } else { winpath::join(rel, &e.name) };
        if e.info.is_dir {
            subdirs.push(path);
        } else if winpath::wildcard_match(pattern, &e.name) {
            files.push((path, e.info));
        }
    }
    if o.subdirs {
        for d in subdirs {
            // An excluded folder is not even created.
            if o.excludes(&format!("{}\\", winpath::join(base, &d))) {
                continue;
            }
            dirs.push(d.clone());
            walk(me, base, &d, pattern, o, files, dirs);
        }
    }
}

/// Creates `dir` and any missing parent.
pub(super) fn ensure_dir<H: Host>(me: &mut Interpreter<H>, dir: &str) {
    if me.host.metadata(dir).is_some() {
        return;
    }
    let parent = winpath::parent(dir);
    if parent != dir {
        ensure_dir(me, &parent);
    }
    let _ = me.host.create_dir(dir);
}

/// Asks a question until the input answers with one of `choices` (upper case), echoing each
/// answer. `None` at the end of the input.
fn ask<H: Host>(me: &mut Interpreter<H>, io: &Io, question: &str, choices: &str) -> Option<char> {
    loop {
        me.out(io, question);
        let line = me.read_line(io)?;
        let c = line.trim_start().chars().next();
        me.outln(io, &c.map(String::from).unwrap_or_default());
        if let Some(c) = c.map(|c| c.to_ascii_uppercase()).filter(|c| choices.contains(*c)) {
            return Some(c);
        }
    }
}

/// `/W`: waits for a key; false at the end of the input.
fn wait_for_key<H: Host>(me: &mut Interpreter<H>, io: &Io) -> bool {
    me.outln(io, "Press any key when ready to begin copying file(s)");
    if matches!(io.stdin, Source::Console) {
        !matches!(me.host.console_read_key(None), Key::End)
    } else {
        me.read_line(io).is_some()
    }
}

/// Ends with *n File(s) copied* (`/L`: *n File(s)*, `/T`: nothing) and an ERRORLEVEL.
fn finish<H: Host>(me: &mut Interpreter<H>, io: &Io, o: &Options, count: usize, code: i32) -> Flow {
    if o.list {
        me.outln(io, &format!("{count} File(s)"));
    } else if !o.tree_only {
        me.outln(io, &format!("{count} File(s) copied"));
    }
    done(me, code)
}

/// The copy is archive; without `/K` it is no longer read-only.
fn settle_attributes<H: Host>(me: &mut Interpreter<H>, o: &Options, source: &FileInfo, to: &str) {
    let Some(now) = me.host.metadata(to) else { return };
    let have = Attributes { readonly: now.readonly, hidden: now.hidden, system: now.system, archive: now.archive };
    let want = Attributes {
        readonly: o.keep_attributes && source.readonly,
        hidden: source.hidden,
        system: source.system,
        archive: true,
    };
    if have != want {
        let _ = me.host.set_attributes(to, want);
    }
}

pub(super) fn xcopy<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut o = Options::default();
    // COPYCMD presets the overwrite question; a switch on the command line wins.
    let copycmd = me.env.get("COPYCMD").unwrap_or("").to_ascii_uppercase();
    if copycmd.contains("/-Y") {
        o.overwrite = Some(false);
    } else if copycmd.contains("/Y") {
        o.overwrite = Some(true);
    }
    let mut paths = Vec::new();
    for a in split_program_args(rest) {
        if !a.starts_with('/') {
            paths.push(a);
        } else if let Err(message) = o.parse(&a) {
            me.errln(io, &message);
            return done(me, 4);
        }
    }
    let (source, dest) = match paths.as_slice() {
        [s] => (s.clone(), ".".to_string()),
        [s, d] => (s.clone(), d.clone()),
        [] => {
            me.errln(io, "Invalid number of parameters");
            return finish(me, io, &o, 0, 4);
        }
        _ => {
            me.errln(io, "Invalid number of parameters");
            return done(me, 4);
        }
    };
    for list in std::mem::take(&mut o.exclude_lists) {
        let path = me.resolve_for_reading(&list);
        match me.host.read_file(&path) {
            Ok(data) => o.excluded.extend(exclusions(&decode(&data))),
            Err(_) => {
                me.errln(io, &format!("Can't read file: {list}"));
                me.errln(io, "");
                return finish(me, io, &o, 0, 4);
            }
        }
    }
    let src_abs = me.abs(&source);
    let trimmed = source.trim_end_matches(['\\', '/']);
    let whole_dir = me.host.metadata(&src_abs).is_some_and(|m| m.is_dir);
    let (base, pattern, shown_base, single) = if whole_dir {
        (src_abs.clone(), "*".to_string(), trimmed.to_string(), false)
    } else {
        let name = winpath::file_name(&src_abs).to_string();
        let shown = trimmed.rfind(['\\', '/']).map(|i| trimmed[..i].to_string()).unwrap_or_default();
        let single = !winpath::has_wildcard(&name);
        if single && me.host.metadata(&src_abs).is_none() {
            me.errln(io, &format!("File not found - {}", winpath::file_name(trimmed)));
            return finish(me, io, &o, 0, 4);
        }
        (winpath::parent(&src_abs), name, shown, single)
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    walk(me, &base, "", &pattern, &o, &mut files, &mut dirs);
    if files.is_empty() && !whole_dir && winpath::has_wildcard(&pattern) {
        let folder_exists = me.host.metadata(&base).is_some();
        me.errln(io, &format!("File not found - {pattern}"));
        return finish(me, io, &o, 0, if folder_exists { 0 } else { 4 });
    }
    if o.wait && !wait_for_key(me, io) {
        return done(me, 2);
    }

    let dest_abs = me.abs(&dest);
    let into_dir = match me.host.metadata(&dest_abs) {
        Some(m) => m.is_dir,
        None if dest.ends_with(['\\', '/']) || (o.assume_dir && !single) => true,
        None => {
            me.outln(io, &format!("Does {dest} specify a file name"));
            me.outln(io, "or directory name on the target");
            match ask(me, io, "(F = file, D = directory)? ", "FD") {
                Some(answer) => answer == 'D',
                None => return done(me, 2),
            }
        }
    };
    let inside = format!("{}\\", base.trim_end_matches('\\')).to_lowercase();
    if into_dir && o.subdirs && dest_abs.to_lowercase().starts_with(&inside) {
        me.errln(io, "Cannot perform a cyclic copy");
        return finish(me, io, &o, 0, 4);
    }

    if !o.list && !o.existing && (o.empty_dirs || o.tree_only) && into_dir {
        ensure_dir(me, &dest_abs);
        for d in &dirs {
            // /T without /E leaves out the folders without a file.
            let inside = format!("{d}\\");
            if !o.empty_dirs && !files.iter().any(|(rel, _)| rel.starts_with(&inside)) {
                continue;
            }
            ensure_dir(me, &winpath::join(&dest_abs, d));
        }
    }
    let mut count = 0;
    for (rel, info) in &files {
        let from = winpath::join(&base, rel);
        let to = if into_dir { winpath::join(&dest_abs, rel) } else { dest_abs.clone() };
        let target = me.host.metadata(&to);
        if !o.selects(&from, info, target.as_ref()) {
            continue;
        }
        let shown = if o.full {
            format!("{from} -> {to}")
        } else if o.existing {
            from.clone()
        } else {
            winpath::join(&shown_base, rel)
        };
        if o.prompt && ask(me, io, &format!("{shown} (Y/N)? "), "YN") != Some('Y') {
            continue;
        }
        let onto_itself = from.eq_ignore_ascii_case(&to);
        if o.overwrite != Some(true) && target.is_some() && !onto_itself {
            match ask(me, io, &format!("Overwrite {to} (Yes/No/All)? "), "YNA") {
                Some('Y') => {}
                Some('A') => o.overwrite = Some(true),
                Some(_) => continue,
                None => return done(me, 2),
            }
        }
        // /T asks about the files too, and then leaves them.
        if o.tree_only {
            continue;
        }
        if !o.prompt && (o.full || !o.quiet) {
            me.outln(io, &shown);
        }
        if onto_itself {
            me.errln(io, "File cannot be copied onto itself");
            return finish(me, io, &o, count, 4);
        }
        if !o.list {
            if target.as_ref().is_some_and(|t| t.readonly) {
                if o.read_only {
                    let _ = me.host.set_attributes(&to, Attributes { archive: true, ..Attributes::default() });
                } else {
                    me.errln(io, "Access denied");
                    if !o.keep_going {
                        return done(me, 4);
                    }
                    continue;
                }
            }
            ensure_dir(me, &winpath::parent(&to));
            if me.host.copy_file(&from, &to).is_err() {
                me.errln(io, "File creation error - The system cannot find the path specified.");
                if !o.keep_going {
                    return finish(me, io, &o, count, 5);
                }
                continue;
            }
            settle_attributes(me, &o, info, &to);
            if o.archive == Some(Archive::Clear) {
                let kept =
                    Attributes { readonly: info.readonly, hidden: info.hidden, system: info.system, archive: false };
                let _ = me.host.set_attributes(&from, kept);
            }
        }
        count += 1;
    }
    finish(me, io, &o, count, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> Option<Date> {
        Some(Date { year, month, day })
    }

    #[test]
    fn dates_are_month_day_year() {
        assert_eq!(Date::parse("01-31-2026"), date(2026, 1, 31));
        assert_eq!(Date::parse("1/2/2026"), date(2026, 1, 2));
        assert_eq!(Date::parse("02-29-2024"), date(2024, 2, 29));
        assert_eq!(Date::parse("01-01-00"), date(2000, 1, 1));
        assert_eq!(Date::parse("01-01-99"), date(1999, 1, 1));
        for bad in ["13-45-2000", "02-30-2000", "02-29-2023", "01.01.2000", "bad", "1-1", "1-1-1-1", "0-1-2000", "-1-1"]
        {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn unknown_switches_are_named_as_xcopy_names_them() {
        let refusal = |arg: &str| Options::default().parse(arg).unwrap_err();
        assert_eq!(refusal("/zz"), "Invalid switch - /z");
        assert_eq!(refusal("/q:x"), "Invalid switch - /q:x");
        assert_eq!(refusal("/d2"), "Invalid switch - /d2");
        assert_eq!(refusal("/-d"), "Invalid switch - /-d");
        assert_eq!(refusal("/d:"), "Invalid switch - /d:");
        assert_eq!(refusal("/s:x"), "Invalid parameter - /s:x");
        assert_eq!(refusal("/exclude"), "Invalid parameter - /e");
        assert_eq!(refusal("/d:01.01.2000"), "Invalid parameter - /d:01.01.2000");
    }

    #[test]
    fn switches_may_share_one_argument() {
        let mut o = Options::default();
        o.parse("/D/Y").unwrap();
        o.parse("/exclude:a.lst+b.lst").unwrap();
        assert_eq!((o.since, o.overwrite), (Some(Since::Destination), Some(true)));
        assert_eq!(o.exclude_lists, ["a.lst", "b.lst"]);
        o.parse("/d:1/2/2026").unwrap();
        assert_eq!(o.since, date(2026, 1, 2).map(Since::Day));
    }

    #[test]
    fn an_exclusion_is_a_part_of_the_full_path() {
        let o = Options { excluded: exclusions(".TMP  \r\n\r\n\\sub\\\r\n*.log").collect(), ..Options::default() };
        assert!(o.excludes("C:\\src\\a.tmp"));
        assert!(o.excludes("C:\\src\\SUB\\b.txt"));
        assert!(!o.excludes("C:\\src\\b.log"));
        assert!(!o.excludes("C:\\src\\a.txt"));
    }
}
