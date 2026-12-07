//! `TREE [path] [/F] [/A]`: the folders below a path, drawn with box characters (`/A`: ASCII).

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Dialect, Flow, Interpreter, Io};
use crate::winpath;

/// The pieces a line is drawn from: a branch with siblings below, the last branch, a line passing
/// by, and a gap.
struct Glyphs {
    tee: &'static str,
    corner: &'static str,
    pipe: &'static str,
    gap: &'static str,
}

const BOX: Glyphs = Glyphs { tee: "├───", corner: "└───", pipe: "│   ", gap: "    " };
const ASCII: Glyphs = Glyphs { tee: "+---", corner: "\\---", pipe: "|   ", gap: "    " };

pub fn tree<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let (mut files, mut ascii) = (false, false);
    let mut path = None;
    for arg in split_program_args(rest) {
        match arg.to_ascii_uppercase().as_str() {
            "/F" => files = true,
            "/A" => ascii = true,
            _ if arg.starts_with('/') => {
                me.errln(io, &format!("Invalid switch - {arg}"));
                return done(me, 1);
            }
            _ => path = Some(arg),
        }
    }
    let full = me.abs(path.as_deref().unwrap_or("."));
    let drive = winpath::drive_of(&full).unwrap_or('C');
    if !me.drive_usable(drive, io) {
        return Flow::Next;
    }
    if !me.host.metadata(&full).is_some_and(|m| m.is_dir) {
        // cmd.exe names the path from the drive's root, upper-cased.
        me.errln(io, &format!("Invalid path - {}", winpath::split_drive(&full).1.to_uppercase()));
        return done(me, 1);
    }
    let volume = me.host.volume(drive).unwrap_or_default();
    let label = volume.label.filter(|l| !l.is_empty());
    let serial = format!("{:04X}-{:04X}", volume.serial >> 16, volume.serial & 0xFFFF);
    match me.dialect {
        Dialect::Cmd => {
            me.outln(
                io,
                &label.map_or("Folder PATH listing".to_string(), |l| format!("Folder PATH listing for volume {l}")),
            );
            me.outln(io, &format!("Volume serial number is {serial}"));
        }
        Dialect::Command => {
            me.outln(io, &format!("Directory PATH listing for Volume {}", label.unwrap_or_default()));
            me.outln(io, &format!("Volume Serial Number is {serial}"));
        }
    }
    me.outln(io, &if path.is_none() { format!("{drive}:.") } else { full.to_uppercase() });
    let glyphs = if ascii { &ASCII } else { &BOX };
    if !branch(me, &full, "", files, glyphs, io) {
        me.outln(io, "No subfolders exist ");
        me.outln(io, "");
    }
    done(me, 0)
}

/// Draws the contents of `dir` below a line prefix; whether it had subfolders.
fn branch<H: Host>(me: &mut Interpreter<H>, dir: &str, prefix: &str, files: bool, g: &Glyphs, io: &Io) -> bool {
    let subdirs = me.matching(dir, "*", Some(true));
    if files {
        let names = me.matching(dir, "*", Some(false));
        let lead = format!("{prefix}{}", if subdirs.is_empty() { g.gap } else { g.pipe });
        for name in &names {
            me.outln(io, &format!("{lead}{name}"));
        }
        if !names.is_empty() {
            // tree.com keeps the trailing blanks of the separator line.
            me.outln(io, &lead);
        }
    }
    for (i, name) in subdirs.iter().enumerate() {
        let last = i + 1 == subdirs.len();
        me.outln(io, &format!("{prefix}{}{name}", if last { g.corner } else { g.tee }));
        let deeper = format!("{prefix}{}", if last { g.gap } else { g.pipe });
        branch(me, &winpath::join(dir, name), &deeper, files, g, io);
    }
    !subdirs.is_empty()
}
