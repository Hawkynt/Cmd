//! `FINDSTR` (cmd only): searches files or standard input for strings or regular expressions
//! (spec §7). Texts, orders and ERRORLEVELs recorded from Windows' `findstr.exe`.

use super::{Input, done};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io, decode};
use crate::winpath;

/// Where a list of strings or files comes from: a file, or standard input (`/`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ListFile {
    Named(String),
    Stdin,
}

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Query {
    /// The search strings of `/C:` and of the first plain argument.
    strings: Vec<String>,
    /// `/G:`: a file of search strings, one per line.
    string_file: Option<ListFile>,
    /// The files to search, as typed: names, or wildcards.
    files: Vec<String>,
    /// `/F:`: a file of file names, one per line.
    file_list: Option<ListFile>,
    /// `/S`: the folders of the named files and everything below.
    recursive: bool,
    ignore_case: bool,
    invert: bool,
    literal: bool,
    begin: bool,
    end: bool,
    number: bool,
    names_only: bool,
    /// What findstr.exe has to say about the switches once it is done (`/q ignored`).
    remarks: Vec<String>,
}

impl Query {
    /// Reads the command line; the error is a complaint that ends the command.
    fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut query = Query::default();
        let mut plain = Vec::new();
        for arg in args {
            match arg.strip_prefix(['/', '-']).filter(|s| !s.is_empty()) {
                Some(switches) => query.switches(switches)?,
                None => plain.push(arg),
            }
        }
        let mut plain = plain.into_iter();
        // Without /C: or /G: the first argument holds the search strings, separated by blanks.
        if query.strings.is_empty() && query.string_file.is_none() {
            let words = plain.next().ok_or("Bad command line")?;
            query.strings = words.split(' ').filter(|s| !s.is_empty()).map(str::to_string).collect();
            if query.strings.is_empty() {
                return Err("Bad command line".into());
            }
        }
        query.files = plain.collect();
        Ok(query)
    }

    /// One argument's switches: letters, run together (`/SN`); one with a value ends the run.
    fn switches(&mut self, text: &str) -> Result<(), String> {
        if text.get(..3).is_some_and(|t| t.eq_ignore_ascii_case("off")) {
            return Ok(()); // /OFFLINE: files kept elsewhere are not passed over here either.
        }
        for (at, letter) in text.char_indices() {
            let value = text[at + letter.len_utf8()..].strip_prefix(':');
            let upper = letter.to_ascii_uppercase();
            if let (Some(value), 'A' | 'C' | 'D' | 'F' | 'G') = (value, upper) {
                if value.is_empty() {
                    return Err(format!("Argument missing after /{letter}"));
                }
                let list = || Some(if value == "/" { ListFile::Stdin } else { ListFile::Named(value.to_string()) });
                match upper {
                    'C' => self.strings.push(value.to_string()),
                    'F' => self.file_list = list(),
                    'G' => self.string_file = list(),
                    _ => {} // Colours and the folder list have no effect here.
                }
                return Ok(());
            }
            match upper {
                'I' => self.ignore_case = true,
                'V' => self.invert = true,
                'L' => self.literal = true,
                'R' => self.literal = false,
                'B' => self.begin = true,
                'E' => self.end = true,
                'X' => (self.begin, self.end) = (true, true),
                'N' => self.number = true,
                'M' => self.names_only = true,
                'S' => self.recursive = true,
                // Offsets are not shown, and files with unprintable characters not passed over.
                'O' | 'P' => {}
                _ => self.remarks.push(format!("/{letter} ignored")),
            }
        }
        Ok(())
    }

    /// Whether a line holds one of the strings.
    fn matches(&self, line: &str) -> bool {
        let folded = |s: &str| if self.ignore_case { s.to_lowercase() } else { s.to_string() };
        let line = folded(line);
        self.strings.iter().map(|s| folded(s)).any(|s| {
            if self.literal {
                return match (self.begin, self.end) {
                    (true, true) => line == s,
                    (true, false) => line.starts_with(&s),
                    (false, true) => line.ends_with(&s),
                    _ => line.contains(&s),
                };
            }
            let mut re = s;
            if self.begin && !re.starts_with('^') {
                re.insert(0, '^');
            }
            if self.end && !re.ends_with('$') {
                re.push('$');
            }
            regex_search(&re, &line)
        })
    }
}

/// The non-empty lines of a list file, or `None` when it cannot be read.
fn list_lines<H: Host>(me: &mut Interpreter<H>, io: &Io, list: &ListFile) -> Option<Vec<String>> {
    let text = match list {
        ListFile::Stdin => me.read_all(io),
        ListFile::Named(name) => decode(&me.host.read_file(&me.resolve_for_reading(name)).ok()?),
    };
    Some(text.lines().map(str::to_string).collect())
}

/// Splits a file argument into its folder as typed (with the separator) and its name or wildcard.
fn split_folder(arg: &str) -> (&str, &str) {
    let at = arg.rfind(|c| winpath::is_sep(c) || c == ':').map_or(0, |i| i + 1);
    arg.split_at(at)
}

/// `/S`: the files in and below `folder` matching one of `patterns`, files and folders in one name
/// order, each named by the folder as typed.
fn walk<H: Host>(me: &Interpreter<H>, folder: &str, patterns: &[&str], out: &mut Vec<String>) {
    let here = if folder.is_empty() { "." } else { folder };
    let mut entries = me.host.read_dir(&me.abs(here)).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    for entry in entries {
        let name = format!("{folder}{}", entry.name);
        if entry.info.is_dir {
            walk(me, &format!("{name}\\"), patterns, out);
        } else if patterns.iter().any(|p| winpath::wildcard_match(p, &entry.name)) {
            out.push(name);
        }
    }
}

/// The files the arguments name, as findstr.exe spells them: the folder as typed, the name as on
/// disk. A name without a match is kept as it is, to be reported.
fn named_files<H: Host>(me: &Interpreter<H>, query: &Query) -> Vec<String> {
    let mut out = Vec::new();
    if query.recursive {
        let mut folders: Vec<(&str, Vec<&str>)> = Vec::new();
        for (folder, pattern) in query.files.iter().map(|f| split_folder(f)) {
            match folders.iter_mut().find(|(f, _)| f.eq_ignore_ascii_case(folder)) {
                Some((_, patterns)) => patterns.push(pattern),
                None => folders.push((folder, vec![pattern])),
            }
        }
        for (folder, patterns) in folders {
            walk(me, folder, &patterns, &mut out);
        }
        return out;
    }
    for file in &query.files {
        let (folder, pattern) = split_folder(file);
        let dir = me.abs(if folder.is_empty() { "." } else { folder });
        let found = me.matching(&dir, pattern, None);
        if found.is_empty() {
            out.push(file.clone());
        }
        out.extend(found.iter().map(|name| format!("{folder}{name}")));
    }
    out
}

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, message: &str) -> Flow {
    me.errln(io, &format!("FINDSTR: {message}"));
    done(me, 2)
}

pub(super) fn findstr<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut query = match Query::parse(split_program_args(rest)) {
        Ok(query) => query,
        Err(message) => return fail(me, io, &message),
    };
    if let Some(list) = query.string_file.take() {
        let Some(lines) = list_lines(me, io, &list) else {
            let ListFile::Named(name) = &list else { unreachable!("standard input can always be read") };
            return fail(me, io, &format!("Cannot read strings from {name}"));
        };
        query.strings.extend(lines.into_iter().filter(|l| !l.is_empty()));
        if query.strings.is_empty() {
            return fail(me, io, "No search strings");
        }
        query.string_file = Some(list);
    }
    let mut files = Vec::new();
    if let Some(list) = &query.file_list {
        match (list_lines(me, io, list), list) {
            (Some(lines), _) => files = lines,
            (None, ListFile::Named(name)) => return fail(me, io, &format!("Cannot read file list from {name}")),
            (None, ListFile::Stdin) => {}
        }
    }
    files.extend(named_files(me, &query));

    let from_stdin = query.files.is_empty() && query.file_list.is_none();
    // One file named in full is searched without naming it.
    let plain = query.files.len() == 1 && query.file_list.is_none() && !query.recursive;
    let show_name = !from_stdin && !(plain && !winpath::has_wildcard(&query.files[0]));
    let mut found = false;
    if from_stdin {
        // Standard input that already gave the strings has nothing left to search.
        if query.string_file != Some(ListFile::Stdin) {
            let mut input = match super::inputs(me, &[], io) {
                Ok(mut inputs) => inputs.remove(0),
                Err(_) => return done(me, 1),
            };
            found = search(me, io, &query, &mut input, None, false);
        }
    }
    for file in files {
        let path = me.resolve_for_reading(&file);
        // A folder is no file to search, and no mistake either.
        if !file.is_empty() && me.host.metadata(&path).is_some_and(|m| m.is_dir) {
            continue;
        }
        match me.host.read_file(&path) {
            Ok(data) => {
                let mut input = Input::of_text(None, &decode(&data));
                found |= search(me, io, &query, &mut input, Some(&file), show_name);
            }
            Err(_) => query.remarks.push(format!("Cannot open {file}")),
        }
    }
    // findstr.exe says what went wrong after what it found.
    for remark in &query.remarks {
        me.errln(io, &format!("FINDSTR: {remark}"));
    }
    done(me, if found { 0 } else { 1 })
}

/// Prints the lines of one input that match (or its name, `/M`); whether there were any.
fn search<H: Host>(
    me: &mut Interpreter<H>,
    io: &Io,
    query: &Query,
    input: &mut Input,
    name: Option<&str>,
    show_name: bool,
) -> bool {
    let mut found = false;
    let mut number = 0;
    while let Some(line) = input.next(me, io) {
        number += 1;
        if query.matches(&line) == query.invert {
            continue;
        }
        found = true;
        if query.names_only {
            if let Some(name) = name {
                me.outln(io, name);
            }
            break;
        }
        let mut out = String::new();
        if let (Some(name), true) = (name, show_name) {
            out.push_str(&format!("{name}:"));
        }
        if query.number {
            out.push_str(&format!("{number}:"));
        }
        out.push_str(&line);
        me.outln(io, &out);
    }
    found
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

#[cfg(test)]
mod tests {
    use super::{ListFile, Query, regex_search, split_folder};

    fn query(text: &str) -> Result<Query, String> {
        Query::parse(crate::argv::split_program_args(text))
    }

    #[test]
    fn the_first_argument_holds_the_strings_unless_a_switch_does() {
        let q = query("/s \"one two\" *.txt").unwrap();
        assert!(q.recursive);
        assert_eq!((q.strings, q.files), (vec!["one".into(), "two".into()], vec!["*.txt".into()]));
        let q = query("/g:words.lst a.txt").unwrap();
        assert_eq!((q.string_file, q.files), (Some(ListFile::Named("words.lst".into())), vec!["a.txt".into()]));
        let q = query("/c:\"one two\" a.txt").unwrap();
        assert_eq!((q.strings, q.files), (vec!["one two".into()], vec!["a.txt".into()]));
    }

    #[test]
    fn switches_run_together_and_a_value_ends_the_run() {
        let q = query("/snc:apple *.log").unwrap();
        assert!(q.recursive && q.number);
        assert_eq!(q.strings, ["apple"]);
        let q = query("-f:/ x").unwrap();
        assert_eq!(q.file_list, Some(ListFile::Stdin));
        assert_eq!(query("/q x").unwrap().remarks, ["/q ignored"]);
        assert!(query("/offline /p x").unwrap().remarks.is_empty());
    }

    #[test]
    fn a_command_line_without_strings_or_values_is_refused() {
        assert_eq!(query("").unwrap_err(), "Bad command line");
        assert_eq!(query("/f:list.lst").unwrap_err(), "Bad command line");
        assert_eq!(query("/g: a.txt").unwrap_err(), "Argument missing after /g");
    }

    #[test]
    fn folders_split_off_as_typed() {
        assert_eq!(split_folder("..\\sub/*.txt"), ("..\\sub/", "*.txt"));
        assert_eq!(split_folder("d:x"), ("d:", "x"));
        assert_eq!(split_folder("x"), ("", "x"));
    }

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
