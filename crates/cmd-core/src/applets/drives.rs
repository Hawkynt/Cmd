//! `SUBST`, `JOIN`, `MOUNTVOL` and `LABEL`: the drive letters and volumes of the host.

use std::io::ErrorKind;

use super::done;
use crate::argv::split_program_args;
use crate::host::{Host, VolumeInfo};
use crate::interp::{Dialect, Flow, Interpreter, Io};

/// `X:` (or `X:\`) → `X`.
fn drive_arg(arg: &str) -> Option<char> {
    match arg.trim_end_matches('\\').as_bytes() {
        [d, b':'] if d.is_ascii_alphabetic() => Some(d.to_ascii_uppercase() as char),
        _ => None,
    }
}

/// The two lines `VOL`, `LABEL` and `TREE` start with.
pub fn volume_lines(drive: char, volume: &VolumeInfo, indent: &str) -> [String; 2] {
    let name = match volume.label.as_deref().filter(|l| !l.is_empty()) {
        Some(label) => format!("{indent}Volume in drive {drive} is {label}"),
        None => format!("{indent}Volume in drive {drive} has no label."),
    };
    let serial = format!("{indent}Volume Serial Number is {:04X}-{:04X}", volume.serial >> 16, volume.serial & 0xFFFF);
    [name, serial]
}

/// The heading MS-DOS 6.22's `VOL` and `DIR` print: an empty line, the label padded to its 11
/// characters (or *has no label*, no period), the serial number (recorded).
pub fn dos_volume_lines(drive: char, volume: &VolumeInfo) -> [String; 3] {
    let name = match volume.label.as_deref().filter(|l| !l.is_empty()) {
        Some(label) => format!(" Volume in drive {drive} is {label:<11}"),
        None => format!(" Volume in drive {drive} has no label"),
    };
    let serial = format!(" Volume Serial Number is {:04X}-{:04X}", volume.serial >> 16, volume.serial & 0xFFFF);
    [String::new(), name, serial]
}

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, message: &str) -> Flow {
    me.errln(io, message);
    done(me, 1)
}

/// `SUBST [X: [path | /D]]`.
pub fn subst<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    match args.as_slice() {
        [] => {
            for (letter, dir) in me.host.substitutions() {
                me.outln(io, &format!("{letter}:\\: => {dir}"));
            }
            done(me, 0)
        }
        [d, switch] if switch.eq_ignore_ascii_case("/D") => match drive_arg(d) {
            Some(letter) if me.host.substitute(letter, None).is_ok() => done(me, 0),
            _ => fail(me, io, &format!("Invalid parameter - {d}")),
        },
        [d, path] => {
            let Some(letter) = drive_arg(d) else { return fail(me, io, &format!("Invalid parameter - {d}")) };
            let full = me.abs(path);
            match me.host.substitute(letter, Some(&full)) {
                Ok(()) => done(me, 0),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => fail(me, io, &format!("Invalid parameter - {d}")),
                Err(_) => fail(me, io, &format!("Path not found - {full}")),
            }
        }
        [one] => fail(me, io, &format!("Incorrect number of parameters - {one}")),
        [_, _, extra, ..] => fail(me, io, &format!("Incorrect number of parameters - {extra}")),
    }
}

/// `JOIN [X: [path | /D]]` (MS-DOS).
pub fn join<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    match args.as_slice() {
        [] => {
            for (letter, dir) in me.host.joins() {
                me.outln(io, &format!("{letter}: => {dir}"));
            }
            done(me, 0)
        }
        [d, switch] if switch.eq_ignore_ascii_case("/D") => match drive_arg(d) {
            Some(letter) if me.host.join(letter, None).is_ok() => done(me, 0),
            _ => fail(me, io, "Invalid parameter"),
        },
        [d, path] => {
            let Some(letter) = drive_arg(d) else { return fail(me, io, "Invalid parameter") };
            let full = me.abs(path);
            match me.host.join(letter, Some(&full)) {
                Ok(()) => done(me, 0),
                Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => fail(me, io, "Directory not empty"),
                Err(_) => fail(me, io, "Invalid parameter"),
            }
        }
        _ => fail(me, io, "Incorrect number of parameters"),
    }
}

const MOUNTVOL_HELP: &str = "Creates, deletes, or lists a volume mount point.

MOUNTVOL [drive:]path VolumeName
MOUNTVOL [drive:]path /D
MOUNTVOL [drive:]path /L
MOUNTVOL [drive:]path /P
MOUNTVOL /R
MOUNTVOL /N
MOUNTVOL /E
MOUNTVOL drive: /S

    path        Specifies the existing NTFS directory where the mount
                point will reside.
    VolumeName  Specifies the volume name that is the target of the mount
                point.
    /D          Removes the volume mount point from the specified directory.
    /L          Lists the mounted volume name for the specified directory.
    /P          Removes the volume mount point from the specified directory,
                dismounts the volume, and makes the volume not mountable.
                You can make the volume mountable again by creating a volume
                mount point.
    /R          Removes volume mount point directories and registry settings
                for volumes that are no longer in the system.
    /N          Disables automatic mounting of new volumes.
    /E          Re-enables automatic mounting of new volumes.
    /S          Mount the EFI System Partition on the given drive.

Possible values for VolumeName along with current mount points are:
";

fn io_error<H: Host>(me: &mut Interpreter<H>, io: &Io, kind: ErrorKind) -> Flow {
    let message = match kind {
        ErrorKind::NotFound => "The system cannot find the file specified.",
        ErrorKind::PermissionDenied => "Access is denied.",
        _ => "The parameter is incorrect.",
    };
    fail(me, io, message)
}

/// `/N` and `/E`: for this session and, in the registry, for the later ones.
fn switch_automount<H: Host>(me: &mut Interpreter<H>, io: &Io, on: bool) -> Flow {
    let mut registry = super::reg::load(me);
    crate::registry::set_automount(&mut registry, on);
    if me.host.registry_save(&registry.to_reg()).is_err() {
        return io_error(me, io, ErrorKind::PermissionDenied);
    }
    me.host.set_automount(on);
    done(me, 0)
}

/// `MOUNTVOL [X: [volume | /D | /L | /P | /S] | /R | /N | /E]` (cmd). Anything else of one argument,
/// or of more than two, lists the volumes (recorded).
pub fn mountvol<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    match args.as_slice() {
        [all] if all.eq_ignore_ascii_case("/R") => {
            me.host.remove_stale_drives();
            done(me, 0)
        }
        [all] if all.eq_ignore_ascii_case("/N") => switch_automount(me, io, false),
        [all] if all.eq_ignore_ascii_case("/E") => switch_automount(me, io, true),
        [d, op] => {
            let Some(letter) = drive_arg(d) else { return io_error(me, io, ErrorKind::InvalidInput) };
            let mount_point = format!("{letter}:\\");
            match op.to_ascii_uppercase().as_str() {
                "/L" => {
                    let found = me.host.volumes().into_iter().find(|v| v.mount_points.contains(&mount_point));
                    match found {
                        Some(v) => {
                            me.outln(io, &format!("    {}", v.name));
                            done(me, 0)
                        }
                        None => io_error(me, io, ErrorKind::NotFound),
                    }
                }
                "/D" | "/P" => match me.host.remove_drive(letter, op.eq_ignore_ascii_case("/P")) {
                    Ok(()) => done(me, 0),
                    Err(e) => io_error(me, io, e.kind()),
                },
                "/S" => match me.host.assign_system_partition(letter) {
                    Ok(()) => done(me, 0),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => fail(me, io, "The directory is not empty."),
                    Err(e) => io_error(me, io, e.kind()),
                },
                _ if op.starts_with("\\\\?\\") => match me.host.assign_volume(letter, op) {
                    Ok(()) => done(me, 0),
                    Err(e) => io_error(me, io, e.kind()),
                },
                _ => io_error(me, io, ErrorKind::InvalidInput),
            }
        }
        _ => {
            for line in MOUNTVOL_HELP.lines() {
                me.outln(io, line);
            }
            for volume in me.host.volumes() {
                me.outln(io, "");
                me.outln(io, &format!("    {}", volume.name));
                if volume.mount_points.is_empty() {
                    me.outln(io, "        *** NO MOUNT POINTS ***");
                }
                for point in &volume.mount_points {
                    me.outln(io, &format!("        {point}"));
                }
            }
            me.outln(io, "");
            done(me, 0)
        }
    }
}

/// `LABEL [X:][label]`.
pub fn label<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let text = rest.trim();
    let (drive, name) = match text.get(..2).and_then(drive_arg) {
        Some(d) => (d, text[2..].trim()),
        None => (crate::winpath::drive_of(me.cwd()).unwrap_or('C'), text),
    };
    if !me.drive_usable(drive, io) {
        return Flow::Next;
    }
    let volume = me.host.volume(drive).unwrap_or_default();
    let fat = volume.file_system.to_ascii_uppercase().starts_with("FAT");
    let mut name = name.to_string();
    if name.is_empty() {
        let indent = if me.dialect == Dialect::Command { " " } else { "" };
        for line in volume_lines(drive, &volume, indent) {
            me.outln(io, &line);
        }
        let limit = if volume.file_system.eq_ignore_ascii_case("NTFS") { 32 } else { 11 };
        me.out(io, &format!("Volume label ({limit} characters, ENTER for none)? "));
        name = me.read_line(io).unwrap_or_default().trim().to_string();
        if name.is_empty() {
            if volume.label.as_deref().is_none_or(str::is_empty) {
                return done(me, 0);
            }
            me.out(io, "\nDelete current volume label (Y/N)? ");
            let answer = me.read_line(io).unwrap_or_default();
            if !answer.trim().eq_ignore_ascii_case("y") {
                return done(me, 0);
            }
        }
    }
    let name = if fat { name.to_uppercase() } else { name };
    match me.host.set_label(drive, &name) {
        Ok(()) => done(me, 0),
        Err(_) => fail(me, io, "Access is denied."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_lines_name_the_label_and_serial() {
        let v = VolumeInfo { label: Some("STICK".into()), serial: 0x1a2b_3c4d, ..Default::default() };
        assert_eq!(volume_lines('B', &v, " "), [" Volume in drive B is STICK", " Volume Serial Number is 1A2B-3C4D"]);
        let none = VolumeInfo::default();
        assert_eq!(volume_lines('C', &none, "")[0], "Volume in drive C has no label.");
        assert_eq!(drive_arg("x:\\"), Some('X'));
        assert_eq!(drive_arg("xy"), None);
    }
}
