//! `FORFILES [/P path] [/M mask] [/S] [/C command] [/D [+|-]{date|days}]` (cmd only): runs a
//! command for each file and folder matching the mask, in the folder that holds it. Texts, streams,
//! order and ERRORLEVELs recorded from Windows' `forfiles.exe` (spec §7).

use super::done;
use crate::argv::split_program_args;
use crate::host::{FileInfo, Host, LocalTime};
use crate::interp::{Flow, Interpreter, Io, parse_int};
use crate::winpath;

/// Which modification dates `/D` lets through.
#[derive(Clone, Copy)]
enum DateFilter {
    /// Modified on or after this day (`+`).
    From(i64),
    /// Modified on or before this day (`-`).
    Until(i64),
}

/// One match, with what the `@` variables need.
struct Found {
    /// The folder that holds it.
    dir: String,
    name: String,
    /// The path below `/P`, as `.\sub\name`.
    relative: String,
    info: FileInfo,
}

pub fn forfiles<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let (mut root, mut mask, mut recurse) = (".".to_string(), "*".to_string(), false);
    let mut command = "cmd /c echo @file".to_string();
    let mut filter = None;
    let mut args = split_program_args(rest).into_iter();
    while let Some(arg) = args.next() {
        let switch = arg.strip_prefix('/').or_else(|| arg.strip_prefix('-')).map(str::to_ascii_uppercase);
        let value = |args: &mut std::vec::IntoIter<String>| args.next();
        match switch.as_deref() {
            Some("P") => root = value(&mut args).unwrap_or_default(),
            Some("M") => mask = value(&mut args).unwrap_or_default(),
            Some("C") => command = value(&mut args).unwrap_or_default(),
            Some("S") => recurse = true,
            Some("D") => {
                let today = day_number(&me.host.now());
                let order = me.date_order();
                match value(&mut args).and_then(|v| parse_date_filter(&v, today, order)) {
                    Some(f) => filter = Some(f),
                    None => return invalid(me, io, &arg),
                }
            }
            _ => return invalid(me, io, &arg),
        }
    }
    let start = me.abs(&root);
    if !me.host.metadata(&start).is_some_and(|m| m.is_dir) {
        me.errln(io, "ERROR: The specified directory does not exist.");
        return done(me, 1);
    }
    let mut found = Vec::new();
    collect(me, &start, ".", &mask, recurse, &mut found);
    if found.is_empty() {
        me.errln(io, &format!("ERROR: Files of type \"{mask}\" not found. "));
        return done(me, 1);
    }
    if let Some(filter) = filter {
        found.retain(|f| {
            let day = f.info.modified.as_ref().map_or(0, day_number);
            match filter {
                DateFilter::From(d) => day >= d,
                DateFilter::Until(d) => day <= d,
            }
        });
        if found.is_empty() {
            me.errln(io, "ERROR: No files found with the specified search criteria.");
            return done(me, 1);
        }
    }
    // forfiles.exe starts its output with an empty line.
    me.outln(io, "");
    let (saved_cwd, saved_errorlevel) = (me.cwd().to_string(), me.errorlevel);
    for f in &found {
        let line = substitute(&command, f, |t| me.short_date(t));
        let ext = me.extensions;
        let (name, args) = crate::parse::split_command(&line, |n| crate::builtins::is_builtin(n, ext));
        if name.is_empty() {
            continue;
        }
        let (name, args) = (name.to_string(), args.to_string());
        me.set_cwd(&f.dir);
        me.run_command(&name, &args, io, false);
        me.set_cwd(&saved_cwd);
    }
    me.errorlevel = saved_errorlevel;
    done(me, 0)
}

fn invalid<H: Host>(me: &mut Interpreter<H>, io: &Io, arg: &str) -> Flow {
    me.errln(io, &format!("ERROR: Invalid argument/option - '{arg}'."));
    me.errln(io, "Type \"FORFILES /?\" for usage.");
    done(me, 1)
}

/// The matches in `dir` (sorted by name, as NTFS lists them), then those in its subfolders.
fn collect<H: Host>(me: &Interpreter<H>, dir: &str, relative: &str, mask: &str, recurse: bool, out: &mut Vec<Found>) {
    let mut entries = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    for e in &entries {
        if winpath::wildcard_match(mask, &e.name) {
            out.push(Found {
                dir: dir.to_string(),
                name: e.name.clone(),
                relative: format!("{relative}\\{}", e.name),
                info: e.info.clone(),
            });
        }
    }
    if recurse {
        for e in entries.iter().filter(|e| e.info.is_dir) {
            collect(me, &winpath::join(dir, &e.name), &format!("{relative}\\{}", e.name), mask, true, out);
        }
    }
}

/// `@file`, `@fname`, `@ext`, `@path`, `@relpath`, `@isdir`, `@fsize`, `@fdate`, `@ftime` (any
/// case) and `0xHH` characters in the command.
/// `short_date` spells `@fdate` when `CMD_DATE_FORMAT` is set.
fn substitute(command: &str, f: &Found, short_date: impl Fn(&LocalTime) -> Option<String>) -> String {
    let (stem, ext) = winpath::split_ext(&f.name);
    let date = f.info.modified.as_ref().map(|t| short_date(t).unwrap_or_else(|| us_date(t))).unwrap_or_default();
    let time = f.info.modified.as_ref().map(us_time).unwrap_or_default();
    let vars: [(&str, String); 9] = [
        ("@relpath", format!("\"{}\"", f.relative)),
        ("@fname", format!("\"{stem}\"")),
        ("@fsize", if f.info.is_dir { "0".into() } else { f.info.size.to_string() }),
        ("@fdate", date),
        ("@ftime", time),
        ("@isdir", if f.info.is_dir { "TRUE".into() } else { "FALSE".into() }),
        ("@file", format!("\"{}\"", f.name)),
        ("@path", format!("\"{}\"", winpath::join(&f.dir, &f.name))),
        ("@ext", format!("\"{}\"", ext.strip_prefix('.').unwrap_or(ext))),
    ];
    let mut out = String::new();
    let mut i = 0;
    'scan: while i < command.len() {
        let rest = &command[i..];
        for (name, value) in &vars {
            if rest.len() >= name.len() && rest[..name.len()].eq_ignore_ascii_case(name) {
                out.push_str(value);
                i += name.len();
                continue 'scan;
            }
        }
        if rest.len() >= 4 && rest[..2].eq_ignore_ascii_case("0x") {
            if let Ok(byte) = u8::from_str_radix(&rest[2..4], 16) {
                out.push(byte as char);
                i += 4;
                continue;
            }
        }
        let c = rest.chars().next().expect("not at the end");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `+days`/`-days` from today, or `+MM/dd/yyyy`/`-MM/dd/yyyy` (no sign: `+`; the day, month and
/// year in the order `CMD_DATE_FORMAT` gives, spec §8).
fn parse_date_filter(text: &str, today: i64, order: crate::clock::DateOrder) -> Option<DateFilter> {
    let (from, body) = match text.chars().next()? {
        '+' => (true, &text[1..]),
        '-' => (false, &text[1..]),
        _ => (true, text),
    };
    let day = if body.contains('/') {
        let parts: Vec<&str> = body.split('/').collect();
        let [a, b, c] = parts.as_slice() else { return None };
        let (m, d, y) = match order {
            crate::clock::DateOrder::MonthDayYear => (a, b, c),
            crate::clock::DateOrder::DayMonthYear => (b, a, c),
            crate::clock::DateOrder::YearMonthDay => (b, c, a),
        };
        let (m, d, y) = (m.parse().ok()?, d.parse().ok()?, y.parse().ok()?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        days_from_civil(y, m, d)
    } else {
        let n = parse_int(body).filter(|n| (0..=32768).contains(n))?;
        if from { today + n } else { today - n }
    };
    Some(if from { DateFilter::From(day) } else { DateFilter::Until(day) })
}

fn day_number(t: &LocalTime) -> i64 {
    days_from_civil(i64::from(t.year), t.month, t.day)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`,
/// public domain).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `@fdate` in the US short date format, as on an English Windows.
fn us_date(t: &LocalTime) -> String {
    format!("{}/{}/{}", t.month, t.day, t.year)
}

/// `@ftime` in the US long time format, as on an English Windows.
fn us_time(t: &LocalTime) -> String {
    let (hour, half) = match t.hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{hour}:{:02}:{:02} {half}", t.minute, t.second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, is_dir: bool, size: u64) -> Found {
        Found {
            dir: "C:\\ff".into(),
            name: name.into(),
            relative: format!(".\\{name}"),
            info: FileInfo { is_dir, size, ..FileInfo::default() },
        }
    }

    #[test]
    fn variables_are_quoted_and_hex_codes_become_characters() {
        let f = found("a.txt", false, 3);
        assert_eq!(
            substitute("cmd /c echo @file @fname @ext @isdir @fsize", &f, |_| None),
            "cmd /c echo \"a.txt\" \"a\" \"txt\" FALSE 3"
        );
        assert_eq!(substitute("0x41 0x22q0x22 @FILE @path", &f, |_| None), "A \"q\" \"a.txt\" \"C:\\ff\\a.txt\"");
        assert_eq!(substitute("@relpath @ext", &found("noext", true, 9), |_| None), "\".\\noext\" \"\"");
        assert_eq!(substitute("@isdir @fsize 0xZZ", &found("d", true, 9), |_| None), "TRUE 0 0xZZ");
    }

    #[test]
    fn dates_count_days_both_ways() {
        const US: crate::clock::DateOrder = crate::clock::DateOrder::MonthDayYear;
        let today = days_from_civil(2026, 12, 7);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert!(matches!(parse_date_filter("-0", today, US), Some(DateFilter::Until(d)) if d == today));
        assert!(matches!(parse_date_filter("+3", today, US), Some(DateFilter::From(d)) if d == today + 3));
        assert!(
            matches!(parse_date_filter("+01/01/2100", today, US), Some(DateFilter::From(d)) if d == days_from_civil(2100, 1, 1))
        );
        assert!(parse_date_filter("13/01/2000", today, US).is_none());
        assert!(parse_date_filter("x", today, US).is_none());
    }

    #[test]
    fn us_formats() {
        let t = LocalTime { year: 2026, month: 3, day: 4, hour: 0, minute: 5, second: 6, ..LocalTime::default() };
        assert_eq!(us_date(&t), "3/4/2026");
        assert_eq!(us_time(&t), "12:05:06 AM");
        assert_eq!(us_time(&LocalTime { hour: 13, ..t }), "1:05:06 PM");
    }
}
