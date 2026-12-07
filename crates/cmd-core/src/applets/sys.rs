//! `SYS [source] X:`: makes a removable medium or disk image bootable with the host's boot loader
//! installer, then copies the system files from `source` (or `CMD_SYS_SOURCE`) to its root.

use std::io::ErrorKind;

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, message: &str) -> Flow {
    me.errln(io, message);
    done(me, 1)
}

pub fn sys<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let (source, target) = match args.as_slice() {
        [t] => (me.env.get("CMD_SYS_SOURCE").map(str::to_string), t.clone()),
        [s, t] => (Some(s.clone()), t.clone()),
        _ => return fail(me, io, "Required parameter missing"),
    };
    let drive = match target.trim_end_matches('\\').as_bytes() {
        [d, b':'] if d.is_ascii_alphabetic() => d.to_ascii_uppercase() as char,
        _ => return fail(me, io, "Invalid drive specification"),
    };
    let source = source.map(|s| me.abs(&s));
    if let Some(s) = &source {
        if !me.host.metadata(s).is_some_and(|m| m.is_dir) {
            return fail(me, io, &format!("SYS: {s} is not a directory."));
        }
    }
    match me.host.make_bootable(drive) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return fail(me, io, "SYS: syslinux is not installed."),
        Err(e) if e.kind() == ErrorKind::InvalidInput => {
            return fail(me, io, "SYS: only a removable medium or a disk image can be made bootable.");
        }
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return fail(me, io, "Access is denied."),
        Err(e) => return fail(me, io, &format!("SYS: {e}")),
    }
    if let Some(dir) = source {
        if !me.drive_usable(drive, io) {
            return Flow::Next;
        }
        for e in me.host.read_dir(&dir).unwrap_or_default().into_iter().filter(|e| !e.info.is_dir) {
            let to = format!("{drive}:\\{}", e.name);
            if me.host.copy_file(&winpath::join(&dir, &e.name), &to).is_err() {
                return fail(me, io, "Insufficient disk space for system");
            }
        }
    }
    me.outln(io, "System transferred");
    done(me, 0)
}
