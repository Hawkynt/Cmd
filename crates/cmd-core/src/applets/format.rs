//! `FORMAT X: [/FS:fs] [/V:label] [/Q] [/F:size] [/A:size] [/Y]`: a removable medium or a disk
//! image only. cmd.exe's dialogue and summary, or MS-DOS 6.22's in the COMMAND dialect.

use std::io::ErrorKind;

use super::{ask_yes_no, done};
use crate::argv::split_program_args;
use crate::bootsector::{self, Geometry};
use crate::host::{FormatRequest, Host};
use crate::interp::{Dialect, Flow, Interpreter, Io};

/// The floppy sizes `/F:` knows, in kilobytes, by the names MS-DOS took.
const FLOPPIES: [(&str, u64); 8] = [
    ("160", 160),
    ("180", 180),
    ("320", 320),
    ("360", 360),
    ("720", 720),
    ("1.2", 1200),
    ("1.44", 1440),
    ("2.88", 2880),
];

/// Bytes of a `/F:` size: `1.44`, `1440`, `1.44M`, `720K`.
fn floppy_bytes(text: &str) -> Option<u64> {
    let t = text.trim().trim_end_matches(['K', 'k', 'M', 'm', 'B', 'b']);
    let kb = FLOPPIES.iter().find(|(name, kb)| *name == t || kb.to_string() == t).map(|(_, kb)| *kb)?;
    // The "1.44 MB" floppy holds 1440 KiB; the "1.2" one 1200 KiB.
    Some(kb * 1024)
}

/// How a size is shown while formatting: floppies as MS-DOS named them (`1.44M`, `720K`), anything
/// larger in megabytes or gigabytes with one decimal.
fn size_name(bytes: u64) -> String {
    let kb = bytes / 1024;
    if let Some((name, _)) = FLOPPIES.iter().find(|(_, k)| *k == kb) {
        return if kb >= 1000 { format!("{name}M") } else { format!("{name}K") };
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 1024.0 { format!("{mb:.1} MB") } else { format!("{:.1} GB", mb / 1024.0) }
}

/// `1,457,664` - thousands grouped.
fn grouped(n: u64) -> String {
    crate::builtins::grouped(n)
}

/// The file system cmd.exe picks for a removable medium: FAT for floppies, FAT32 up to 32 GB,
/// exFAT above.
fn default_fs(size: u64) -> &'static str {
    if size <= 4 << 20 {
        "FAT"
    } else if size <= 32 << 30 {
        "FAT32"
    } else {
        "EXFAT"
    }
}

struct Args {
    drive: char,
    fs: Option<String>,
    label: Option<String>,
    quick: bool,
    floppy: Option<u64>,
    cluster: Option<u32>,
    yes: bool,
}

fn parse(rest: &str) -> Result<Args, String> {
    let mut args = Args { drive: ' ', fs: None, label: None, quick: false, floppy: None, cluster: None, yes: false };
    for a in split_program_args(rest) {
        let upper = a.to_ascii_uppercase();
        let value = |prefix: &str| a[prefix.len()..].to_string();
        if upper.starts_with("/FS:") {
            args.fs = Some(value("/FS:").to_ascii_uppercase());
        } else if upper.starts_with("/V:") {
            args.label = Some(value("/V:"));
        } else if upper == "/Q" {
            args.quick = true;
        } else if upper == "/Y" {
            args.yes = true;
        } else if upper.starts_with("/F:") {
            args.floppy = Some(
                floppy_bytes(&value("/F:"))
                    .ok_or_else(|| "Invalid media or Track 0 bad - disk unusable.".to_string())?,
            );
        } else if upper.starts_with("/A:") {
            let v = value("/A:").to_ascii_uppercase();
            let n = v.strip_suffix('K').map(|k| k.parse::<u32>().map(|k| k * 1024)).unwrap_or_else(|| v.parse());
            args.cluster = Some(n.map_err(|_| "Invalid parameter".to_string())?);
        } else if let [d, b':'] = a.as_bytes() {
            args.drive = d.to_ascii_uppercase() as char;
        } else {
            return Err(format!("Invalid parameter - {a}"));
        }
    }
    if args.drive == ' ' {
        return Err("Required parameter missing -".into());
    }
    Ok(args)
}

/// How a file system is named in messages: Windows' spelling for its own, lower case for the rest
/// (`exFAT`, `NTFS`, `ext4`).
fn display_fs(fs: &str) -> String {
    match fs {
        "FAT" | "FAT32" | "NTFS" => fs.to_string(),
        "EXFAT" => "exFAT".into(),
        other => other.to_ascii_lowercase(),
    }
}

/// cmd.exe's lines after *Format complete.*
fn cmd_summary(g: &Geometry, size: u64) -> Vec<String> {
    let mut out = vec![
        format!("{:>15} total disk space.", size_name(g.total().max(1).min(size.max(g.total())))),
        format!("{:>15} are available.", size_name(g.available())),
        String::new(),
        format!("{:>15} bytes in each allocation unit.", grouped(g.cluster)),
        format!("{:>15} allocation units available on disk.", grouped(g.free_clusters())),
        String::new(),
    ];
    if let Some(bits) = g.fat_bits {
        out.push(format!("{bits:>15} bits in each FAT entry."));
        out.push(String::new());
    }
    out.push(format!("Volume Serial Number is {:04X}-{:04X}", g.serial >> 16, g.serial & 0xFFFF));
    out
}

/// MS-DOS 6.22's lines after the volume label.
fn dos_summary(g: &Geometry) -> Vec<String> {
    vec![
        String::new(),
        format!("{:>13} bytes total disk space", grouped(g.total())),
        format!("{:>13} bytes available on disk", grouped(g.available())),
        String::new(),
        format!("{:>13} bytes in each allocation unit.", grouped(g.cluster)),
        format!("{:>13} allocation units available on disk.", grouped(g.free_clusters())),
        String::new(),
        format!("Volume Serial Number is {:04X}-{:04X}", g.serial >> 16, g.serial & 0xFFFF),
    ]
}

fn fatal<H: Host>(me: &mut Interpreter<H>, io: &Io, message: &str) -> Flow {
    me.errln(io, message);
    done(me, 4)
}

pub fn format<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = match parse(rest) {
        Ok(a) => a,
        Err(e) => return fatal(me, io, &e),
    };
    let dos = me.dialect == Dialect::Command;
    if let Some(fs) = &args.fs {
        if !me.host.file_systems().contains(fs) {
            return fatal(me, io, &format!("The {fs} file system is not supported."));
        }
    }
    loop {
        let drive = args.drive;
        if !args.yes {
            me.outln(io, &format!("Insert new {} for drive {drive}:", if dos { "diskette" } else { "disk" }));
            me.out(io, "and press ENTER when ready...");
            let _ = me.read_line(io);
            me.outln(io, "");
        }
        let target = match me.host.format_prepare(drive, args.floppy) {
            Ok(t) => t,
            Err(e) => {
                let message = match e.kind() {
                    ErrorKind::NotFound if dos => "Invalid drive specification".to_string(),
                    ErrorKind::NotFound => "Invalid drive specification.".to_string(),
                    ErrorKind::InvalidInput => {
                        "Cannot format a drive that is not a removable medium or a disk image.".into()
                    }
                    ErrorKind::PermissionDenied => "Access is denied.".into(),
                    _ => format!("Format failed: {e}"),
                };
                return fatal(me, io, &message);
            }
        };
        let fs = args.fs.clone().unwrap_or_else(|| default_fs(target.size).to_string());
        let size = size_name(target.size);
        if dos {
            me.outln(io, "");
            me.outln(io, "Checking existing disk format.");
        } else {
            me.outln(io, &format!("The type of the file system is {}.", display_fs(&fs)));
        }
        if args.quick {
            me.outln(io, &format!("QuickFormatting {size}"));
        } else {
            me.outln(io, &format!("{} {size}", if dos { "Formatting" } else { "Verifying" }));
            let step = (target.size / 100).max(1 << 20);
            let mut offset = 0;
            while offset < target.size {
                let len = step.min(target.size - offset);
                if let Err(e) = me.host.format_erase(drive, offset, len) {
                    me.outln(io, "");
                    let message = if e.kind() == ErrorKind::PermissionDenied {
                        "Access is denied.".into()
                    } else {
                        format!("Format failed: {e}")
                    };
                    me.host.format_finish(drive);
                    return fatal(me, io, &message);
                }
                offset += len;
                me.out(io, &format!("{} percent completed.\r", offset * 100 / target.size));
            }
            me.outln(io, "");
        }
        let mut label = args.label.clone();
        if !dos {
            if fs.starts_with("FAT") {
                me.outln(io, "Initializing the File Allocation Table (FAT)...");
            }
            if label.is_none() && !args.yes {
                let limit = if fs == "NTFS" { 32 } else { 11 };
                me.out(io, &format!("Volume label ({limit} characters, ENTER for none)? "));
                label = me.read_line(io).map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
                me.outln(io, "");
            }
            me.outln(io, "Creating file system structures.");
        }
        let t = me.host.now();
        let request = FormatRequest {
            file_system: Some(fs.clone()),
            label: label.clone().map(|l| if fs.starts_with("FAT") { l.to_uppercase() } else { l }),
            serial: bootsector::dos_serial(
                t.year as u16,
                t.month as u8,
                t.day as u8,
                t.hour as u8,
                t.minute as u8,
                t.second as u8,
                t.centisecond as u8,
            ),
            cluster: args.cluster,
        };
        let made = me.host.format_make(drive, &request);
        let geometry = match made {
            Ok(sector) => bootsector::read(&sector),
            Err(e) => {
                me.host.format_finish(drive);
                let message = match e.kind() {
                    ErrorKind::PermissionDenied => "Access is denied.".to_string(),
                    ErrorKind::NotFound => format!("Format failed: the tool for {fs} is not installed."),
                    _ => format!("Format failed: {e}"),
                };
                return fatal(me, io, &message);
            }
        };
        me.outln(io, "Format complete.");
        if dos && label.is_none() && !args.yes {
            me.outln(io, "");
            me.out(io, "Volume label (11 characters, ENTER for none)? ");
            label = me.read_line(io).map(|l| l.trim().to_uppercase()).filter(|l| !l.is_empty());
            if let Some(l) = &label {
                let _ = me.host.set_label(drive, l);
            }
        }
        me.host.format_finish(drive);
        let geometry = geometry.or_else(|| {
            let v = me.host.volume(drive)?;
            Some(Geometry {
                file_system: v.file_system,
                cluster: v.cluster.max(1),
                clusters: v.total / v.cluster.max(1),
                fat_bits: None,
                serial: v.serial,
            })
        });
        if let Some(g) = geometry {
            let lines = if dos { dos_summary(&g) } else { cmd_summary(&g, target.size) };
            for line in lines {
                me.outln(io, &line);
            }
        }
        if !dos || args.yes {
            return done(me, 0);
        }
        me.outln(io, "");
        if !ask_yes_no(me, io, "Format another (Y/N)?") {
            return done(me, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floppy_sizes_and_names() {
        assert_eq!(floppy_bytes("1.44"), Some(1_474_560));
        assert_eq!(floppy_bytes("720K"), Some(737_280));
        assert_eq!(floppy_bytes("1440"), Some(1_474_560));
        assert_eq!(floppy_bytes("99"), None);
        assert_eq!(size_name(1_474_560), "1.44M");
        assert_eq!(size_name(737_280), "720K");
        assert_eq!(size_name(8 << 30), "8.0 GB");
        assert_eq!(default_fs(1_474_560), "FAT");
        assert_eq!(default_fs(16 << 30), "FAT32");
        assert_eq!(default_fs(64 << 30), "EXFAT");
    }

    #[test]
    fn arguments_are_checked() {
        assert!(parse("").is_err());
        assert_eq!(parse("a: /fs:ext4").unwrap().fs.as_deref(), Some("EXT4"));
        let a = parse("a: /q /v:Games /f:1.44 /a:4k").unwrap();
        assert_eq!((a.drive, a.quick, a.label.as_deref(), a.cluster), ('A', true, Some("Games"), Some(4096)));
    }
}
