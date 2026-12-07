//! `DELTREE [/Y] path…` (MS-DOS 6): deletes directories with everything in them, and files.

use super::{ask_yes_no, done};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

fn remove_tree<H: Host>(me: &mut Interpreter<H>, dir: &str) {
    for e in me.host.read_dir(dir).unwrap_or_default() {
        let path = winpath::join(dir, &e.name);
        if e.info.is_dir {
            remove_tree(me, &path);
        } else {
            let _ = me.host.remove_file(&path);
        }
    }
    let _ = me.host.remove_dir(dir);
}

pub fn deltree<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let yes = args.iter().any(|a| a.eq_ignore_ascii_case("/Y"));
    let specs: Vec<&String> = args.iter().filter(|a| !a.starts_with('/')).collect();
    if specs.is_empty() {
        me.errln(io, "Required parameter missing");
        return done(me, 1);
    }
    for spec in specs {
        let full = me.abs(spec);
        let dir = winpath::parent(&full);
        let pattern = winpath::file_name(&full).to_string();
        let shown_dir = winpath::parent(spec);
        let mut entries = me.host.read_dir(&dir).unwrap_or_default();
        entries.retain(|e| winpath::wildcard_match(&pattern, &e.name));
        entries.sort_by_key(|e| e.name.to_lowercase());
        for e in entries {
            let path = winpath::join(&dir, &e.name);
            let shown = if spec.contains(['\\', ':']) { winpath::join(&shown_dir, &e.name) } else { e.name.clone() };
            let question = if e.info.is_dir {
                format!("Delete directory \"{shown}\" and all its subdirectories? [yn] ")
            } else {
                format!("Delete file \"{shown}\"? [yn] ")
            };
            if !yes && !ask_yes_no(me, io, &question) {
                continue;
            }
            me.outln(io, &format!("Deleting {shown}..."));
            if e.info.is_dir {
                remove_tree(me, &path);
            } else {
                let _ = me.host.remove_file(&path);
            }
        }
    }
    done(me, 0)
}
