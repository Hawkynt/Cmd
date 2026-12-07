//! `REPLACE source [destination] [/A] [/P] [/R] [/S] [/U] [/W]`: copies files over the ones of the
//! same name in the destination (with `/S` in its subfolders too), or with `/A` adds the ones it
//! lacks. Texts, streams and ERRORLEVELs recorded from Windows' `replace.exe` and from MS-DOS 6.22's
//! (spec §7): COMMAND frames each line with an empty one, upper-cases paths and ends with a count.

use super::{ask_yes_no, done};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Dialect, Flow, Interpreter, Io};
use crate::winpath;

#[derive(Default)]
struct Options {
    add: bool,
    prompt: bool,
    read_only: bool,
    subdirs: bool,
    update: bool,
    wait: bool,
}

pub fn replace<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let dos = me.dialect == Dialect::Command;
    let mut o = Options::default();
    let mut paths = Vec::new();
    for arg in split_program_args(rest) {
        match arg.to_ascii_uppercase().as_str() {
            "/A" => o.add = true,
            "/P" => o.prompt = true,
            "/R" => o.read_only = true,
            "/S" => o.subdirs = true,
            "/U" => o.update = true,
            "/W" => o.wait = true,
            _ if arg.starts_with('/') => {
                let pad = if dos { "  " } else { "" };
                me.errln(io, &format!("Invalid switch - {arg}{pad}"));
                return finish(me, io, &o, 11);
            }
            _ => paths.push(arg),
        }
    }
    let Some(source) = paths.first().cloned() else {
        me.errln(io, "Source path required");
        return finish(me, io, &o, 11);
    };
    if o.add && (o.subdirs || o.update) {
        me.errln(io, "Invalid parameter combination");
        return finish(me, io, &o, 11);
    }
    let shown = |p: &str| if dos { p.to_uppercase() } else { p.to_string() };
    let destination = me.abs(paths.get(1).map_or(".", String::as_str));
    if !me.host.metadata(&destination).is_some_and(|m| m.is_dir) {
        if dos {
            me.outln(io, &format!("Path not found - {}", shown(&destination)));
        } else {
            me.errln(io, &format!("Path not found - {}", shown(&destination)));
        }
        return finish(me, io, &o, 3);
    }
    let source_full = me.abs(&source);
    let (source_dir, pattern) = match me.host.metadata(&source_full) {
        Some(m) if m.is_dir => (source_full.clone(), "*".to_string()),
        _ => (winpath::parent(&source_full), winpath::file_name(&source_full).to_string()),
    };
    let files: Vec<String> = me.matching(&source_dir, &pattern, Some(false));
    if files.is_empty() {
        if dos {
            me.outln(io, "");
            me.outln(io, &format!("No files found - {}", shown(&source_full)));
            return done(me, 2);
        }
        return done(me, 0);
    }
    if o.wait {
        me.out(io, "Press any key to continue . . .");
        me.host.console_wait_key();
        me.outln(io, "");
    }
    // The targets: with /A the files the destination lacks, otherwise those it has (/S: anywhere
    // below it), walked in name order.
    let mut targets = Vec::new();
    for name in &files {
        let from = winpath::join(&source_dir, name);
        if o.add {
            let to = winpath::join(&destination, name);
            if me.host.metadata(&to).is_none() {
                targets.push((from, to));
            }
        } else {
            let mut found = Vec::new();
            find_named(me, &destination, name, o.subdirs, &mut found);
            targets.extend(found.into_iter().map(|to| (from.clone(), to)));
        }
    }
    let verb = if o.add { "Adding" } else { "Replacing" };
    let mut count = 0;
    for (from, to) in targets {
        if o.update && !newer(me, &from, &to) {
            continue;
        }
        if o.prompt && !ask_yes_no(me, io, &format!("{} {}? (Y/N)", if o.add { "Add" } else { "Replace" }, shown(&to)))
        {
            continue;
        }
        if !o.read_only && me.host.metadata(&to).is_some_and(|m| m.readonly) {
            me.errln(io, &format!("Access denied - {}", shown(&to)));
            continue;
        }
        if me.host.copy_file(&from, &to).is_err() {
            me.errln(io, &format!("Access denied - {}", shown(&to)));
            continue;
        }
        if dos {
            me.outln(io, "");
        }
        me.outln(io, &format!("{verb} {}", shown(&to)));
        count += 1;
    }
    if dos {
        me.outln(io, "");
        let what = if o.add { "added" } else { "replaced" };
        match count {
            0 => me.outln(io, &format!("No files {what}")),
            n => me.outln(io, &format!("{n} file(s) {what}")),
        }
    } else if count == 0 {
        me.outln(io, if o.add { "No files added" } else { "No files replaced" });
    }
    done(me, 0)
}

/// After an error: Windows' replace.exe still reports *No files replaced* (*added* with /A) on
/// stdout; MS-DOS's does not.
fn finish<H: Host>(me: &mut Interpreter<H>, io: &Io, o: &Options, code: i32) -> Flow {
    if me.dialect == Dialect::Command {
        if code == 3 {
            me.outln(io, "");
            me.outln(io, "No files replaced");
        }
    } else {
        me.outln(io, if o.add { "No files added" } else { "No files replaced" });
    }
    done(me, code)
}

/// The files called `name` in `dir` and, with `deep`, in its subfolders, walked in name order with
/// each folder entered where it comes.
fn find_named<H: Host>(me: &Interpreter<H>, dir: &str, name: &str, deep: bool, out: &mut Vec<String>) {
    let mut entries = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    for e in entries {
        let path = winpath::join(dir, &e.name);
        if e.info.is_dir {
            if deep {
                find_named(me, &path, name, true, out);
            }
        } else if e.name.eq_ignore_ascii_case(name) {
            out.push(path);
        }
    }
}

/// True when `from` was modified after `to`.
fn newer<H: Host>(me: &Interpreter<H>, from: &str, to: &str) -> bool {
    let time = |p: &str| me.host.metadata(p).and_then(|m| m.modified);
    match (time(from), time(to)) {
        (Some(a), Some(b)) => a > b,
        _ => true,
    }
}
