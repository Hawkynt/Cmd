//! `XCOPY source [destination] [/S] [/E] [/I] [/Q] [/F] [/L] [/Y | /-Y] [/C] [/H] [/T]`

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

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
}

impl Options {
    fn apply(&mut self, switch: &str) -> bool {
        match switch {
            "S" => self.subdirs = true,
            "E" => {
                self.subdirs = true;
                self.empty_dirs = true
            }
            "I" => self.assume_dir = true,
            "Q" => self.quiet = true,
            "F" => self.full = true,
            "L" => self.list = true,
            "Y" => self.overwrite = Some(true),
            "-Y" => self.overwrite = Some(false),
            "C" => self.keep_going = true,
            "H" => self.hidden = true,
            "T" => self.tree_only = true,
            // Accepted, without effect here: verification, restartable mode, attributes, buffering.
            "V" | "Z" | "J" | "K" | "R" | "N" | "O" | "X" | "B" | "W" | "G" => {}
            _ => return false,
        }
        true
    }
}

/// Files under `base` (relative paths, files of a directory before its subdirectories, names
/// sorted) and, when recursing, every subdirectory.
fn walk<H: Host>(
    me: &Interpreter<H>,
    base: &str,
    rel: &str,
    pattern: &str,
    o: &Options,
    files: &mut Vec<String>,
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
            files.push(path);
        }
    }
    if o.subdirs {
        for d in subdirs {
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

/// Reads an answer from the input, echoes it and returns its first character upper-cased.
fn answer<H: Host>(me: &mut Interpreter<H>, io: &Io) -> Option<char> {
    let line = me.read_line(io)?;
    let c = line.trim_start().chars().next()?;
    me.outln(io, &c.to_string());
    Some(c.to_ascii_uppercase())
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
        if let Some(switches) = a.strip_prefix('/') {
            for s in switches.split('/').filter(|s| !s.is_empty()) {
                if !o.apply(&s.to_ascii_uppercase()) {
                    me.errln(io, &format!("Invalid switch - /{s}"));
                    return done(me, 4);
                }
            }
        } else {
            paths.push(a);
        }
    }
    let (source, dest) = match paths.as_slice() {
        [s] => (s.clone(), ".".to_string()),
        [s, d] => (s.clone(), d.clone()),
        _ => {
            me.errln(io, "Invalid number of parameters");
            return done(me, 4);
        }
    };
    let src_abs = me.abs(&source);
    let trimmed = source.trim_end_matches(['\\', '/']);
    let (base, pattern, shown_base, single) = if me.host.metadata(&src_abs).is_some_and(|m| m.is_dir) {
        (src_abs.clone(), "*".to_string(), trimmed.to_string(), false)
    } else {
        let name = winpath::file_name(&src_abs).to_string();
        let shown = trimmed.rfind(['\\', '/']).map(|i| trimmed[..i].to_string()).unwrap_or_default();
        let single = !winpath::has_wildcard(&name);
        if single && me.host.metadata(&src_abs).is_none() {
            me.errln(io, &format!("File not found - {}", winpath::file_name(trimmed)));
            me.outln(io, "0 File(s) copied");
            return done(me, 4);
        }
        (winpath::parent(&src_abs), name, shown, single)
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    walk(me, &base, "", &pattern, &o, &mut files, &mut dirs);
    if files.is_empty() && !o.tree_only {
        me.errln(io, &format!("File not found - {pattern}"));
        me.outln(io, "0 File(s) copied");
        return done(me, 1);
    }

    let dest_abs = me.abs(&dest);
    let dest_meta = me.host.metadata(&dest_abs);
    let into_dir = match dest_meta {
        Some(m) => m.is_dir,
        None if dest.ends_with(['\\', '/']) || (o.assume_dir && !single) => true,
        None => loop {
            me.outln(io, &format!("Does {dest} specify a file name"));
            me.outln(io, "or directory name on the target");
            me.out(io, "(F = file, D = directory)? ");
            match answer(me, io) {
                Some('F') => break false,
                Some('D') => break true,
                Some(_) => continue,
                None => return done(me, 4),
            }
        },
    };

    if !o.list && (o.empty_dirs || o.tree_only) && into_dir {
        ensure_dir(me, &dest_abs);
        for d in &dirs {
            ensure_dir(me, &winpath::join(&dest_abs, d));
        }
    }
    let mut copied = 0;
    if !o.tree_only {
        for rel in &files {
            let from = winpath::join(&base, rel);
            let to = if into_dir { winpath::join(&dest_abs, rel) } else { dest_abs.clone() };
            let shown = if shown_base.is_empty() { rel.clone() } else { winpath::join(&shown_base, rel) };
            if !o.list && o.overwrite != Some(true) && me.host.metadata(&to).is_some() {
                me.out(io, &format!("Overwrite {to} (Yes/No/All)? "));
                match answer(me, io) {
                    Some('Y') => {}
                    Some('A') => o.overwrite = Some(true),
                    _ => continue,
                }
            }
            if o.full {
                me.outln(io, &format!("{from} -> {to}"));
            } else if !o.quiet {
                me.outln(io, &shown);
            }
            if !o.list {
                ensure_dir(me, &winpath::parent(&to));
                if me.host.copy_file(&from, &to).is_err() {
                    me.errln(io, "File creation error - The system cannot find the path specified.");
                    if !o.keep_going {
                        me.outln(io, &format!("{copied} File(s) copied"));
                        return done(me, 5);
                    }
                    continue;
                }
            }
            copied += 1;
        }
    }
    me.outln(io, &if o.list { format!("{copied} File(s)") } else { format!("{copied} File(s) copied") });
    done(me, 0)
}
