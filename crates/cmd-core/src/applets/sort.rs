//! `SORT [/R] [/+n] [/C] [/UNIQUE] [/L locale] [/O file] [file]`: texts, orders and ERRORLEVELs
//! recorded from Windows' `sort.exe` (spec §7).

use std::cmp::Ordering;
use std::io::Write;

use super::{done, inputs};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Dialect, Flow, Interpreter, Io};

/// Lists up to this long are put in order by exchange, as the C library's `qsort` does it.
const SHORT_LIST: usize = 8;

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
struct Options {
    reverse: bool,
    /// The 1-based column the sort key starts at (`/+n`).
    column: usize,
    case_sensitive: bool,
    unique: bool,
    input: Option<String>,
    output: Option<String>,
}

impl Options {
    /// Reads the command line; the error is the complaint to print. `lenient`: unknown switches
    /// are passed over (COMMAND, whose SORT has only `/R` and `/+n`).
    fn parse(args: Vec<String>, lenient: bool) -> Result<Self, &'static str> {
        let mut o = Self { reverse: false, column: 1, case_sensitive: false, unique: false, input: None, output: None };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let Some(switch) = arg.strip_prefix('/').map(str::to_ascii_uppercase) else {
                if o.input.replace(arg).is_some() {
                    return Err("Input file specified two times.");
                }
                continue;
            };
            let mut value = || args.next().ok_or("Invalid switch.");
            match switch.as_str() {
                "R" | "REV" | "REVERSE" => o.reverse = true,
                "C" | "CASE" | "CASE_SENSITIVE" => o.case_sensitive = true,
                "UNIQUE" => o.unique = true,
                "O" | "OUTPUT" => o.output = Some(value()?),
                "L" | "LOCALE" if !value()?.eq_ignore_ascii_case("C") => return Err("Invalid locale."),
                "L" | "LOCALE" => {}
                // Memory, record length and folder for temporary files: a sort needs none here.
                "M" | "MEMORY" | "REC" | "RECORD_MAXIMUM" | "T" | "TEMPORARY" => {
                    value()?;
                }
                _ => match switch.strip_prefix('+') {
                    Some(column) => o.column = parse_column(column)?,
                    None if lenient => {}
                    None => return Err("Invalid switch."),
                },
            }
        }
        Ok(o)
    }

    /// The part of a line that counts: from the column on, nothing when the line is shorter.
    fn key<'a>(&self, line: &'a str) -> &'a str {
        line.char_indices().nth(self.column - 1).map_or("", |(at, _)| &line[at..])
    }

    /// By key, then by the whole line.
    fn compare(&self, a: &str, b: &str) -> Ordering {
        let text = |a: &str, b: &str| {
            let folded = a.to_lowercase().cmp(&b.to_lowercase());
            // Letters that differ in case only: the small one comes first.
            if self.case_sensitive { folded.then_with(|| b.cmp(a)) } else { folded }
        };
        let order = text(self.key(a), self.key(b)).then_with(|| text(a, b));
        if self.reverse { order.reverse() } else { order }
    }

    fn sort(&self, mut lines: Vec<String>) -> Vec<String> {
        if self.unique {
            let mut seen = std::collections::HashSet::new();
            lines.retain(|l| seen.insert(if self.case_sensitive { l.clone() } else { l.to_lowercase() }));
        }
        if lines.len() > SHORT_LIST {
            lines.sort_by(|a, b| self.compare(a, b));
            return lines;
        }
        // The greatest line left goes to the end, over and over: lines that compare equal may
        // change places, and scripts that sort by column see it.
        for last in (1..lines.len()).rev() {
            let mut greatest = 0;
            for i in 1..=last {
                if self.compare(&lines[i], &lines[greatest]).is_gt() {
                    greatest = i;
                }
            }
            lines.swap(greatest, last);
        }
        lines
    }
}

/// The number after `/+`: its leading digits, at least 1.
fn parse_column(text: &str) -> Result<usize, &'static str> {
    let digits = text.find(|c: char| !c.is_ascii_digit()).map_or(text, |end| &text[..end]);
    digits.parse().ok().filter(|n| *n > 0).ok_or("Sort position must be greater than zero.")
}

pub(super) fn sort<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let options = match Options::parse(split_program_args(rest), me.dialect == Dialect::Command) {
        Ok(options) => options,
        Err(message) => {
            me.errln(io, message);
            me.errln(io, "");
            return done(me, 1);
        }
    };
    let sources = match inputs(me, options.input.as_slice(), io) {
        Ok(sources) => sources,
        Err(file) => {
            me.errln(io, &format!("{file}The system cannot find the file specified."));
            return done(me, 1);
        }
    };
    let mut lines = Vec::new();
    for mut input in sources {
        while let Some(line) = input.next(me, io) {
            lines.push(line);
        }
    }
    let lines = options.sort(lines);
    // The output file may be the input file: it is opened once everything is read.
    if let Some(name) = &options.output {
        let newline = me.host.newline();
        let text: String = lines.iter().flat_map(|l| [l.as_str(), newline]).collect();
        let path = me.abs(name);
        let written = me.host.create_file(&path, false).and_then(|mut f| f.write_all(text.as_bytes()));
        if written.is_err() {
            me.errln(io, &format!("{name}The system cannot find the path specified."));
            return done(me, 1);
        }
        return done(me, 0);
    }
    for line in lines {
        me.outln(io, &line);
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(switches: &str, lines: &[&str]) -> Vec<String> {
        let options = Options::parse(split_program_args(switches), false).unwrap();
        options.sort(lines.iter().map(|l| l.to_string()).collect())
    }

    #[test]
    fn a_column_sorts_by_what_follows_it() {
        let lines = ["xxb", "yya", "z", "wwc"];
        assert_eq!(sorted("/+3", &lines), ["z", "yya", "xxb", "wwc"]);
        assert_eq!(sorted("/+3 /r", &lines), ["wwc", "xxb", "yya", "z"]);
        // No line reaches the column: the whole lines decide.
        assert_eq!(sorted("/+10", &lines), ["wwc", "xxb", "yya", "z"]);
    }

    #[test]
    fn equal_keys_fall_back_to_the_line_and_equal_lines_change_places() {
        let lines = ["1x", "2x", "0x", "1X", "3"];
        assert_eq!(sorted("/+2", &lines), ["3", "0x", "1X", "1x", "2x"]);
        assert_eq!(sorted("/+2 /r", &lines), ["2x", "1X", "1x", "0x", "3"]);
    }

    #[test]
    fn case_and_duplicates() {
        let lines = ["dup", "dup", "Dup", "a"];
        assert_eq!(sorted("/unique", &lines), ["a", "dup"]);
        assert_eq!(sorted("/case", &lines), ["a", "dup", "dup", "Dup"]);
    }

    #[test]
    fn wrong_command_lines_are_refused() {
        let refusal = |text: &str| Options::parse(split_program_args(text), false).unwrap_err();
        for column in ["/+0", "/+-1", "/+x", "/+"] {
            assert_eq!(refusal(column), "Sort position must be greater than zero.");
        }
        assert_eq!(refusal("/z"), "Invalid switch.");
        assert_eq!(refusal("a.txt /o"), "Invalid switch.");
        assert_eq!(refusal("/l X"), "Invalid locale.");
        assert_eq!(refusal("a.txt b.txt"), "Input file specified two times.");
        assert_eq!(Options::parse(vec!["/+3x".into()], false).unwrap().column, 3);
    }
}
