//! `WHERE [/R dir] [/Q] [/F] [/T] pattern…` (cmd only): where the files that match are (spec §7).
//! Texts, orders and ERRORLEVELs recorded from Windows' `where.exe`.

use super::done;
use crate::argv::split_program_args;
use crate::host::{FileInfo, Host, LocalTime};
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

/// Where one pattern is looked for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// The current directory and `PATH`.
    SearchPath,
    /// `$env:pattern`: the folders a variable lists.
    Variable(String),
    /// `path:pattern`: folders separated by `;`.
    Folders(String),
}

/// One pattern of the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pattern {
    /// As typed, for the messages.
    text: String,
    place: Place,
    /// The file name or wildcard.
    name: String,
}

impl Pattern {
    fn parse(text: &str) -> Self {
        let (place, name) = match (text.strip_prefix('$'), text.rfind(':')) {
            (Some(rest), Some(_)) => {
                let (variable, name) = rest.split_once(':').unwrap_or((rest, ""));
                (Place::Variable(variable.to_string()), name)
            }
            (None, Some(colon)) => (Place::Folders(text[..colon].to_string()), &text[colon + 1..]),
            (_, None) => (Place::SearchPath, text),
        };
        Self { text: text.to_string(), place, name: name.to_string() }
    }

    /// The names the pattern stands for: itself, then with each extension of `PATHEXT`.
    fn names(&self, extensions: &[String]) -> Vec<String> {
        let name = self.name.trim_end_matches('.');
        std::iter::once(name.to_string()).chain(extensions.iter().map(|e| format!("{name}{e}"))).collect()
    }
}

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Query {
    /// `/R`: the folder to search with everything below it.
    root: Option<String>,
    quiet: bool,
    quoted: bool,
    details: bool,
    patterns: Vec<Pattern>,
}

impl Query {
    /// Reads the command line; the error is the lines to print.
    fn parse(args: Vec<String>) -> Result<Self, Vec<String>> {
        let invalid =
            |what: String| vec![format!("ERROR: Invalid syntax. {what}"), "Type \"WHERE /?\" for usage.".into()];
        let mut query = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let Some(switch) = arg.strip_prefix(['/', '-']).filter(|s| !s.is_empty()) else {
                query.patterns.push(Pattern::parse(&arg));
                continue;
            };
            let repeated = match switch.to_ascii_uppercase().as_str() {
                "R" => {
                    let value = args.next().ok_or_else(|| invalid(format!("Value expected for '{arg}'.")))?;
                    query.root.replace(value).is_some()
                }
                "Q" => std::mem::replace(&mut query.quiet, true),
                "F" => std::mem::replace(&mut query.quoted, true),
                "T" => std::mem::replace(&mut query.details, true),
                _ => {
                    return Err(vec![
                        format!("ERROR: Invalid argument or option - '{arg}'."),
                        "Type \"WHERE /?\" for usage help.".into(),
                    ]);
                }
            };
            if repeated {
                return Err(invalid(format!("'{arg}' option is not allowed more than '1' time(s).")));
            }
        }
        if query.patterns.is_empty() {
            return Err(invalid("Default argument is missing.".into()));
        }
        for pattern in &query.patterns {
            let problem = match (&query.root, &pattern.place) {
                (Some(_), Place::Variable(_)) => "\"$env:pattern\" cannot be used with /R.",
                (Some(_), Place::Folders(_)) => "\"path:pattern\" format cannot be used with /R.",
                (None, Place::Folders(_)) if pattern.name.contains(winpath::is_sep) => {
                    "Invalid pattern is specified in \"path:pattern\"."
                }
                _ => continue,
            };
            return Err(vec![format!("ERROR: {problem}")]);
        }
        Ok(query)
    }

    /// A found file as WHERE prints it.
    fn line(&self, path: &str, info: Option<&FileInfo>) -> String {
        let shown = if self.quoted { format!("\"{path}\"") } else { path.to_string() };
        match info.filter(|_| self.details) {
            Some(info) => {
                format!("{:>10}   {}  {shown}", info.size, info.modified.as_ref().map(stamp).unwrap_or_default())
            }
            None => shown,
        }
    }
}

/// `12/23/2026    8:42:27 PM`.
fn stamp(t: &LocalTime) -> String {
    let (hour, half) = (t.hour % 12, if t.hour < 12 { "AM" } else { "PM" });
    let hour = if hour == 0 { 12 } else { hour };
    format!("{}/{}/{}    {hour}:{:02}:{:02} {half}", t.month, t.day, t.year, t.minute, t.second)
}

/// `/R`: the files of `dir` in name order, each once for every pattern it matches, then those of its
/// subfolders. `hits` counts each pattern's.
fn walk<H: Host>(
    me: &Interpreter<H>,
    dir: &str,
    names: &[Vec<String>],
    hits: &mut [usize],
    out: &mut Vec<(String, FileInfo)>,
) {
    let mut entries = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    for e in entries.iter().filter(|e| !e.info.is_dir) {
        for (names, hits) in names.iter().zip(hits.iter_mut()) {
            if names.iter().any(|n| winpath::wildcard_match(n, &e.name)) {
                *hits += 1;
                out.push((winpath::join(dir, &e.name), e.info.clone()));
            }
        }
    }
    for e in entries.iter().filter(|e| e.info.is_dir) {
        walk(me, &winpath::join(dir, &e.name), names, hits, out);
    }
}

/// The files in one folder that go by one of `names`, in the order of the names.
fn in_folder<H: Host>(me: &Interpreter<H>, dir: &str, names: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in names {
        for file in me.matching(dir, name, Some(false)) {
            if !found.contains(&file) {
                found.push(file);
            }
        }
    }
    found.iter().map(|f| winpath::join(dir, f)).collect()
}

pub(super) fn where_files<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    if args.is_empty() {
        for line in crate::help::text("WHERE", me.dialect).unwrap_or_default().lines() {
            me.outln(io, line);
        }
        return done(me, 2);
    }
    let query = match Query::parse(args) {
        Ok(query) => query,
        Err(lines) => {
            for line in lines {
                me.errln(io, &line);
            }
            return done(me, 2);
        }
    };
    let extensions: Vec<String> = me
        .env
        .get("PATHEXT")
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_string)
        .collect();
    let names: Vec<Vec<String>> = query.patterns.iter().map(|p| p.names(&extensions)).collect();
    let mut hits = vec![0; names.len()];
    let mut files: Vec<(String, FileInfo)> = Vec::new();
    if let Some(root) = &query.root {
        let dir = me.abs(root);
        let problem = match me.host.metadata(&dir) {
            None => "ERROR: The system cannot find the file specified.",
            Some(m) if !m.is_dir => "ERROR: Invalid directory specified.",
            Some(_) => "",
        };
        if !problem.is_empty() {
            me.errln(io, problem);
            return done(me, 2);
        }
        walk(me, &dir, &names, &mut hits, &mut files);
    } else {
        for ((pattern, names), hits) in query.patterns.iter().zip(&names).zip(&mut hits) {
            let list = match &pattern.place {
                Place::SearchPath => format!(".;{}", me.env.get("PATH").unwrap_or("")),
                Place::Folders(list) => list.clone(),
                Place::Variable(name) => match me.env.get(name) {
                    Some(list) => list.to_string(),
                    None => {
                        me.errln(io, &format!("ERROR: Environment variable \"{name}\" is not found."));
                        continue;
                    }
                },
            };
            for dir in list.split(';').map(|d| d.trim_matches('"')).filter(|d| !d.is_empty()) {
                for path in in_folder(me, &me.abs(dir), names) {
                    *hits += 1;
                    let info = me.host.metadata(&path).unwrap_or_default();
                    files.push((path, info));
                }
            }
        }
    }
    let found = !files.is_empty();
    if query.quiet {
        return done(me, if found { 0 } else { 1 });
    }
    for (path, info) in &files {
        me.outln(io, &query.line(path, Some(info)));
    }
    if !found {
        me.errln(io, "INFO: Could not find files for the given pattern(s).");
        return done(me, 1);
    }
    for (pattern, _) in query.patterns.iter().zip(&hits).filter(|(_, hits)| **hits == 0) {
        me.errln(io, &format!("INFO: Could not find \"{}\".", pattern.text));
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str) -> Result<Query, Vec<String>> {
        Query::parse(split_program_args(text))
    }

    #[test]
    fn a_pattern_may_name_its_place() {
        let of = |text: &str| {
            let p = Pattern::parse(text);
            (p.place, p.name)
        };
        assert_eq!(of("cmd.exe"), (Place::SearchPath, "cmd.exe".into()));
        assert_eq!(of("$PATHS:*.dll"), (Place::Variable("PATHS".into()), "*.dll".into()));
        assert_eq!(of("C:\\a;D:\\b:x.txt"), (Place::Folders("C:\\a;D:\\b".into()), "x.txt".into()));
        assert_eq!(of("$D"), (Place::SearchPath, "$D".into()));
    }

    #[test]
    fn a_pattern_stands_for_the_program_extensions_too() {
        let names = |text: &str| Pattern::parse(text).names(&[".EXE".into(), ".BAT".into()]);
        assert_eq!(names("run"), ["run", "run.EXE", "run.BAT"]);
        assert_eq!(names("noext."), ["noext", "noext.EXE", "noext.BAT"]);
    }

    #[test]
    fn wrong_command_lines_are_refused() {
        let refusal = |text: &str| query(text).unwrap_err()[0].clone();
        assert_eq!(refusal("/r"), "ERROR: Invalid syntax. Value expected for '/r'.");
        assert_eq!(refusal("/r t"), "ERROR: Invalid syntax. Default argument is missing.");
        assert_eq!(refusal("/f /f x"), "ERROR: Invalid syntax. '/f' option is not allowed more than '1' time(s).");
        assert_eq!(refusal("/r t $D:x"), "ERROR: \"$env:pattern\" cannot be used with /R.");
        assert_eq!(refusal("/r t d:x"), "ERROR: \"path:pattern\" format cannot be used with /R.");
        assert_eq!(refusal("C:\\t\\a.txt"), "ERROR: Invalid pattern is specified in \"path:pattern\".");
        assert_eq!(
            query("/z x").unwrap_err(),
            ["ERROR: Invalid argument or option - '/z'.", "Type \"WHERE /?\" for usage help."]
        );
    }

    #[test]
    fn details_show_size_and_time() {
        let modified =
            LocalTime { year: 2026, month: 12, day: 9, hour: 20, minute: 14, second: 5, ..Default::default() };
        let info = FileInfo { size: 339968, modified: Some(modified), ..Default::default() };
        let q = query("/t /f x").unwrap();
        assert_eq!(q.line("C:\\cmd.exe", Some(&info)), "    339968   12/9/2026    8:14:05 PM  \"C:\\cmd.exe\"");
        assert_eq!(stamp(&LocalTime { hour: 0, ..modified }), "12/9/2026    12:14:05 AM");
    }
}
