//! `FC [/B] [/C] [/N] [/W] [/L] file1 file2`.
//!
//! The line comparison is ported from Wine's `programs/fc/fc.c` (Copyright 2018 Fabian Maurer,
//! Copyright 2024 Hans Leidekker for CodeWeavers; LGPL-2.1-or-later, see
//! `THIRD-PARTY-NOTICE.Wine.txt`): the longest run of equal lines splits the files recursively into
//! copied, deleted and inserted sections, and each difference is printed with one line of context
//! before and after. Unlike Wine, a deletion followed by equal lines is closed with `*****` as
//! cmd.exe does. `/B`, `/N` and `/W` are this project's own.

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Copy,
    Delete,
    Insert,
}

#[derive(Clone, Copy, Debug)]
struct Section {
    kind: Kind,
    start: usize,
    len: usize,
}

struct Options {
    ignore_case: bool,
    numbers: bool,
    blanks: bool,
    /// MS-DOS 6.22's FC.EXE: no context before lines only one file has at its end, and one more
    /// empty line after the report (recorded).
    dos: bool,
}

fn normalized(line: &str, o: &Options) -> String {
    let line = if o.blanks { line.split_whitespace().collect::<Vec<_>>().join(" ") } else { line.to_string() };
    if o.ignore_case { line.to_lowercase() } else { line }
}

/// Splits as Wine does: at LF or CRLF; a last line without one still counts.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop();
    }
    lines
}

struct Diff<'a> {
    a: Vec<String>,
    b: Vec<String>,
    sections: Vec<Section>,
    changes: usize,
    _text: std::marker::PhantomData<&'a ()>,
}

impl Diff<'_> {
    fn common_length(&self, mut i: usize, a_end: usize, mut j: usize, b_end: usize) -> usize {
        let mut len = 0;
        while i < a_end && j < b_end && self.a[i] == self.b[j] {
            i += 1;
            j += 1;
            len += 1;
        }
        len
    }

    fn diff(&mut self, a_start: usize, a_end: usize, b_start: usize, b_end: usize) {
        let mut best = (0, 0, 0);
        for i in a_start..a_end {
            for j in b_start..b_end {
                let len = self.common_length(i, a_end, j, b_end);
                if len > best.2 {
                    best = (i, j, len);
                }
            }
        }
        if best.2 > 0 {
            let (i, j, len) = best;
            self.diff(a_start, i, b_start, j);
            self.sections.push(Section { kind: Kind::Copy, start: i, len });
            self.diff(i + len, a_end, j + len, b_end);
            return;
        }
        if a_start < a_end {
            self.sections.push(Section { kind: Kind::Delete, start: a_start, len: a_end - a_start });
            self.changes += 1;
        }
        if b_start < b_end {
            self.sections.push(Section { kind: Kind::Insert, start: b_start, len: b_end - b_start });
            self.changes += 1;
        }
    }
}

/// The report of a line comparison, or `None` when the files are equal.
fn compare_lines(name1: &str, text1: &str, name2: &str, text2: &str, o: &Options) -> Option<Vec<String>> {
    let (raw1, raw2) = (split_lines(text1), split_lines(text2));
    let mut d = Diff {
        a: raw1.iter().map(|l| normalized(l, o)).collect(),
        b: raw2.iter().map(|l| normalized(l, o)).collect(),
        sections: Vec::new(),
        changes: 0,
        _text: std::marker::PhantomData,
    };
    d.diff(0, raw1.len(), 0, raw2.len());
    if d.changes == 0 {
        return None;
    }
    let line = |lines: &[&str], i: usize| {
        if o.numbers { format!("{:>5}:  {}", i + 1, lines[i]) } else { lines[i].to_string() }
    };
    // Context comes from the first file; Wine shows none when either file is a single line.
    let context = |i: usize| (raw1.len() >= 2 && raw2.len() >= 2).then(|| line(&raw1, i));
    let mut out = Vec::new();
    let s = &d.sections;
    for (k, section) in s.iter().enumerate() {
        let mut before = s[..k].iter().rev().find(|x| x.kind == Kind::Copy).map(|x| x.start + x.len - 1);
        let after = s[k + 1..].iter().find(|x| x.kind == Kind::Copy).map(|x| x.start);
        let paired = matches!((section.kind, s.get(k + 1)), (Kind::Delete, Some(Section { kind: Kind::Insert, .. })))
            || (section.kind == Kind::Insert && k > 0 && s[k - 1].kind == Kind::Delete);
        if o.dos && after.is_none() && !paired {
            before = None;
        }
        let ctx = |out: &mut Vec<String>, at: Option<usize>| out.extend(at.and_then(context));
        match section.kind {
            Kind::Copy => {}
            Kind::Delete => {
                out.push(format!("***** {name1}"));
                ctx(&mut out, before);
                out.extend((0..section.len).map(|i| line(&raw1, section.start + i)));
                ctx(&mut out, after);
                match s.get(k + 1) {
                    Some(next) if next.kind == Kind::Insert => {}
                    _ => {
                        out.push(format!("***** {name2}"));
                        ctx(&mut out, before);
                        ctx(&mut out, after);
                        out.push("*****".into());
                        out.push(String::new());
                    }
                }
            }
            Kind::Insert => {
                let after_delete = k > 0 && s[k - 1].kind == Kind::Delete;
                if !after_delete {
                    out.push(format!("***** {name1}"));
                    ctx(&mut out, before);
                    ctx(&mut out, after);
                }
                out.push(format!("***** {name2}"));
                ctx(&mut out, before);
                out.extend((0..section.len).map(|i| line(&raw2, section.start + i)));
                ctx(&mut out, after);
                out.push("*****".into());
                out.push(String::new());
            }
        }
    }
    if o.dos {
        out.push(String::new());
    }
    Some(out)
}

/// The report of a byte comparison: `OFFSET: XX YY` per differing byte, then which file is longer.
fn compare_bytes(name1: &str, a: &[u8], name2: &str, b: &[u8]) -> Option<Vec<String>> {
    let mut out: Vec<String> = a
        .iter()
        .zip(b)
        .enumerate()
        .filter(|(_, (x, y))| x != y)
        .map(|(i, (x, y))| format!("{i:08X}: {x:02X} {y:02X}"))
        .collect();
    if a.len() > b.len() {
        out.push(format!("FC: {name1} longer than {name2}"));
    } else if b.len() > a.len() {
        out.push(format!("FC: {name2} longer than {name1}"));
    }
    if out.is_empty() {
        return None;
    }
    out.push(String::new());
    Some(out)
}

pub fn fc<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let dos = me.dialect == crate::interp::Dialect::Command;
    let mut o = Options { ignore_case: false, numbers: false, blanks: false, dos };
    let mut binary = false;
    let mut names = Vec::new();
    for arg in split_program_args(rest) {
        match arg.to_ascii_uppercase().as_str() {
            "/B" => binary = true,
            "/C" => o.ignore_case = true,
            "/N" => o.numbers = true,
            "/W" => o.blanks = true,
            "/L" | "/A" | "/U" | "/T" => {}
            s if s.starts_with("/LB") || (s.starts_with('/') && s[1..].bytes().all(|c| c.is_ascii_digit())) => {}
            s if s.starts_with('/') => {
                me.errln(io, "FC: Invalid Switch");
                return done(me, 2);
            }
            _ => names.push(arg),
        }
    }
    let [name1, name2] = names.as_slice() else {
        if dos {
            // FC.EXE of MS-DOS 6.22 reports on stdout; only this sets ERRORLEVEL (recorded).
            me.outln(io, "FC: Insufficient number of filespecs");
            return done(me, 1);
        }
        me.errln(io, "FC: Insufficient number of file specifications");
        return done(me, 2);
    };
    if dos {
        // FC.EXE of MS-DOS 6.22 finds its first file, so a wildcard matches and APPEND answers only
        // with /X:ON, and opens its second (recorded). Each match is compared with the second file.
        let full1 = me.resolve_for_finding(name1);
        let dir = winpath::parent(&full1);
        let folder = &name1[..name1.len() - winpath::file_name(name1).len()];
        let found = me.matching(&dir, winpath::file_name(&full1), Some(false));
        if found.is_empty() {
            me.outln(io, &format!("File(s) not found : {}", name1.to_uppercase()));
            return done(me, 0);
        }
        let path2 = me.resolve_for_reading(name2);
        for f in found {
            let shown = format!("{folder}{f}").to_uppercase();
            compare_files(me, io, (&shown, &winpath::join(&dir, &f)), (&name2.to_uppercase(), &path2), binary, &o);
        }
        return done(me, 0);
    }
    // fc.exe names the first file with its folder as typed and its name as it is spelled on disk,
    // the second in upper case (recorded; Wine keeps both as typed). The header comes before a
    // file that cannot be opened is reported.
    let full1 = me.resolve_for_reading(name1);
    // The folder's listing has the spelling: canonicalizing keeps the case typed on a
    // case-insensitive file system (macOS).
    let on_disk = me.matching(&winpath::parent(&full1), winpath::file_name(&full1), Some(false)).into_iter().next();
    let typed_name = winpath::file_name(name1);
    let name1 = match on_disk {
        Some(disk) if disk.eq_ignore_ascii_case(typed_name) => {
            format!("{}{disk}", &name1[..name1.len() - typed_name.len()])
        }
        _ => name1.clone(),
    };
    let path2 = me.resolve_for_reading(name2);
    let code = compare_files(me, io, (&name1, &full1), (&name2.to_uppercase(), &path2), binary, &o);
    done(me, code)
}

/// Compares two files under the names FC shows for them: the header, then the report or the file
/// that cannot be opened. Returns cmd's exit code (COMMAND's FC always exits with 0).
fn compare_files<H: Host>(
    me: &mut Interpreter<H>,
    io: &Io,
    (name1, path1): (&str, &str),
    (name2, path2): (&str, &str),
    binary: bool,
    o: &Options,
) -> i32 {
    me.outln(io, &format!("Comparing files {name1} and {name2}"));
    let mut data = Vec::new();
    for (name, path) in [(name1, path1), (name2, path2)] {
        match me.host.read_file(path) {
            Ok(bytes) => data.push(bytes),
            Err(_) => {
                if o.dos {
                    me.outln(io, &format!("FC: cannot open {} - No such file or directory", name.to_uppercase()));
                    me.outln(io, "");
                    return 0;
                }
                me.errln(io, &format!("FC: cannot open {} - No such file or folder", name.to_uppercase()));
                me.errln(io, "");
                return 2;
            }
        }
    }
    let report = if binary {
        compare_bytes(name1, &data[0], name2, &data[1])
    } else {
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        compare_lines(name1, &text(&data[0]), name2, &text(&data[1]), o)
    };
    match report {
        None => {
            me.outln(io, "FC: no differences encountered");
            me.outln(io, "");
            0
        }
        Some(lines) => {
            for l in lines {
                me.outln(io, &l);
            }
            if o.dos { 0 } else { 1 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(a: &str, b: &str) -> Option<String> {
        let o = Options { ignore_case: false, numbers: false, blanks: false, dos: false };
        compare_lines("a.txt", a, "b.txt", b, &o).map(|l| l.join("\n"))
    }

    #[test]
    fn ms_dos_shows_no_context_before_lines_only_one_file_has_at_its_end() {
        let o = Options { ignore_case: false, numbers: false, blanks: false, dos: true };
        let got = compare_lines("A", "1\n2\n3\n", "B", "1\n2\n3\n4\n", &o).unwrap().join("\n");
        assert_eq!(got, "***** A\n***** B\n4\n*****\n\n");
        let got = compare_lines("A", "1\n2\n3\n", "B", "1\n2\nX\n", &o).unwrap().join("\n");
        assert_eq!(got, "***** A\n2\n3\n***** B\n2\nX\n*****\n\n");
    }

    #[test]
    fn equal_files_have_no_report() {
        assert_eq!(lines("x\ny\n", "x\ny\n"), None);
    }

    // As Wine prints `fc` of two one-line files: no context, since either file is a single line.
    #[test]
    fn a_changed_single_line() {
        assert_eq!(lines("hi\n", "ho\n").unwrap(), "***** a.txt\nhi\n***** b.txt\nho\n*****\n");
    }

    #[test]
    fn a_change_shows_one_line_of_context_each_side() {
        let got = lines("one\ntwo\nthree\n", "one\nTWO\nthree\n").unwrap();
        assert_eq!(got, "***** a.txt\none\ntwo\nthree\n***** b.txt\none\nTWO\nthree\n*****\n");
    }

    #[test]
    fn a_deleted_line_is_closed_like_cmd() {
        let got = lines("one\ntwo\nthree\n", "one\nthree\n").unwrap();
        assert_eq!(got, "***** a.txt\none\ntwo\nthree\n***** b.txt\none\nthree\n*****\n");
    }

    #[test]
    fn options_change_what_is_equal() {
        let o = Options { ignore_case: true, numbers: false, blanks: true, dos: false };
        assert_eq!(compare_lines("a", "A  b\n", "b", "a b\n", &o), None);
        let n = Options { ignore_case: false, numbers: true, blanks: false, dos: false };
        let got = compare_lines("a", "x\ny\n", "b", "x\nz\n", &n).unwrap();
        assert_eq!(got[1], "    1:  x");
    }

    #[test]
    fn bytes_compare_by_offset() {
        let got = compare_bytes("a", b"ABCD", "b", b"ABXDE").unwrap();
        assert_eq!(got, vec!["00000002: 43 58", "FC: b longer than a", ""]);
        assert_eq!(compare_bytes("a", b"x", "b", b"x"), None);
    }
}
