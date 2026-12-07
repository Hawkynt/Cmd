//! `FORMAT` and `SYS` on this host: a removable medium (its device, which we write ourselves when
//! we may and otherwise ask udisks to format through polkit) or a disk image file.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use cmd_core::host::{DriveKind, FormatRequest};

use crate::drives::DriveMap;
use crate::mkfs;

/// A medium being formatted.
pub struct Target {
    drive: char,
    path: PathBuf,
    image: bool,
    /// We may write the device (or image) ourselves; otherwise udisks formats it.
    writable: bool,
    /// A full format: zeros first. udisks does that itself when we cannot write.
    erase: bool,
    size: u64,
}

impl Target {
    /// Bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// A disk image rather than a device.
    pub fn is_image(&self) -> bool {
        self.image
    }
}

/// The size of a block device or a file.
fn size_of(path: &Path) -> io::Result<u64> {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if let Ok(sectors) = std::fs::read_to_string(format!("/sys/class/block/{name}/size")) {
            if let Ok(n) = sectors.trim().parse::<u64>() {
                return Ok(n * 512);
            }
        }
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::End(0))
}

/// The device or image file of a drive that may be formatted or made bootable, unmounted and
/// detached; `InvalidInput` for any other drive (C:, Z:, a folder mapping, an optical disc).
fn release(drives: &DriveMap, drive: char) -> io::Result<(PathBuf, bool)> {
    match drives.kind(drive) {
        None => Err(io::ErrorKind::NotFound.into()),
        Some(DriveKind::Image) => {
            drives.detach(drive);
            Ok((drives.image(drive).ok_or(io::ErrorKind::NotFound)?, true))
        }
        Some(DriveKind::Removable) => {
            let device = drives.device(drive).ok_or(io::ErrorKind::NotFound)?;
            if !drives.unmount(drive) && drives.root(drive).is_some() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok((device, false))
        }
        Some(_) => Err(io::ErrorKind::InvalidInput.into()),
    }
}

pub fn prepare(drives: &DriveMap, drive: char, floppy_bytes: Option<u64>) -> io::Result<Target> {
    let (path, image) = release(drives, drive)?;
    if image {
        let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
        let current = file.metadata()?.len();
        match floppy_bytes {
            Some(bytes) => file.set_len(bytes)?,
            // A new image without /F: becomes a 1.44 MB floppy.
            None if current == 0 => file.set_len(1_474_560)?,
            None => {}
        }
    } else if floppy_bytes.is_some() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "/F: sizes an image, not a device"));
    }
    let writable = OpenOptions::new().write(true).open(&path).is_ok();
    Ok(Target { drive, size: size_of(&path)?, path, image, writable, erase: false })
}

pub fn erase(target: &mut Target, offset: u64, len: u64) -> io::Result<()> {
    if !target.writable {
        target.erase = true;
        return Ok(());
    }
    let mut f = OpenOptions::new().write(true).open(&target.path)?;
    f.seek(SeekFrom::Start(offset))?;
    let zeros = vec![0u8; 1 << 20];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        f.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    f.flush()
}

/// The empty folder handed to the tools that build a file system from one.
fn empty_source() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let dir = home.join("tmp").join(format!("cmd-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn tool_error(fs: &str, output: &std::process::Output) -> io::Error {
    let text = String::from_utf8_lossy(&output.stderr);
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    let kind = if text.contains("ermission denied") { io::ErrorKind::PermissionDenied } else { io::ErrorKind::Other };
    io::Error::new(kind, format!("mkfs.{} - {line}", fs.to_ascii_lowercase()))
}

/// The object path udisks gives a block device: `/dev/sdb1` → `…/block_devices/sdb1`, with every
/// byte outside `[A-Za-z0-9]` escaped as `_xx`.
pub fn udisks_object(device: &Path) -> String {
    let name = device.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut escaped = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() {
            escaped.push(b as char);
        } else {
            escaped.push_str(&format!("_{b:02x}"));
        }
    }
    format!("/org/freedesktop/UDisks2/block_devices/{escaped}")
}

/// A GVariant string literal.
fn gvariant_string(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The `Block.Format` call udisks takes: its type name and options.
pub fn udisks_format_args(fs: &str, label: Option<&str>, erase: bool) -> (String, String) {
    let kind = match fs {
        "FAT" | "FAT32" => "vfat".to_string(),
        other => other.to_ascii_lowercase(),
    };
    let mut options = Vec::new();
    if let Some(l) = label.filter(|l| !l.is_empty()) {
        options.push(format!("'label': <{}>", gvariant_string(l)));
    }
    if erase {
        options.push("'erase': <'zero'>".to_string());
    }
    if fs == "FAT32" {
        options.push("'mkfs-args': <['-F', '32']>".to_string());
    }
    (kind, format!("{{{}}}", options.join(", ")))
}

fn udisks_format(target: &Target, request: &FormatRequest, fs: &str) -> io::Result<()> {
    let (kind, options) = udisks_format_args(fs, request.label.as_deref(), target.erase);
    let output = Command::new("gdbus")
        .args(["call", "--system", "--dest", "org.freedesktop.UDisks2", "--object-path"])
        .arg(udisks_object(&target.path))
        .args(["--method", "org.freedesktop.UDisks2.Block.Format", "--timeout", "86400"])
        .arg(kind)
        .arg(options)
        .output()
        .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    if text.contains("NotAuthorized") || text.contains("not authorized") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Err(io::Error::other(text.trim().to_string()))
}

pub fn make(target: &Target, request: &FormatRequest) -> io::Result<Vec<u8>> {
    let fs = request.file_system.as_deref().unwrap_or("FAT");
    if target.writable {
        let tools = mkfs::tools();
        let tool = mkfs::tool_for(&tools, fs).ok_or(io::ErrorKind::NotFound)?;
        let source = empty_source()?;
        let job = mkfs::Job {
            fs,
            target: &target.path,
            label: request.label.as_deref(),
            serial: request.serial,
            cluster: request.cluster,
            source: &source,
        };
        let output = Command::new(tool).args(mkfs::arguments(&job)).stdin(std::process::Stdio::null()).output();
        let _ = std::fs::remove_dir_all(&source);
        let output = output?;
        if !output.status.success() {
            return Err(tool_error(fs, &output));
        }
        // Tools that write an image (cramfs, jffs2, …) leave the file at the image's size.
        if target.image && size_of(&target.path)? < target.size {
            OpenOptions::new().write(true).open(&target.path)?.set_len(target.size)?;
        }
    } else {
        udisks_format(target, request, fs)?;
    }
    let mut sector = vec![0u8; 512];
    match File::open(&target.path).and_then(|mut f| f.read_exact(&mut sector)) {
        Ok(()) => Ok(sector),
        Err(_) => Ok(Vec::new()),
    }
}

pub fn finish(drives: &DriveMap, target: Target) {
    if !target.image {
        drives.remount(target.drive);
    }
}

/// `syslinux --install` on the medium or image; `NotFound` when syslinux is missing.
pub fn make_bootable(drives: &DriveMap, drive: char) -> io::Result<()> {
    let syslinux = crate::mkfs::find_program("syslinux").ok_or(io::ErrorKind::NotFound)?;
    let (path, image) = release(drives, drive)?;
    let output = Command::new(syslinux).arg("--install").arg(&path).stdin(std::process::Stdio::null()).output();
    if !image {
        drives.remount(drive);
    }
    let output = output?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    if text.contains("ermission denied") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Err(io::Error::other(
        text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("syslinux failed").trim().to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn udisks_names_and_options() {
        assert_eq!(udisks_object(Path::new("/dev/sdb1")), "/org/freedesktop/UDisks2/block_devices/sdb1");
        assert_eq!(udisks_object(Path::new("/dev/mmcblk0p1")), "/org/freedesktop/UDisks2/block_devices/mmcblk0p1");
        assert_eq!(udisks_object(Path::new("/dev/dm-0")), "/org/freedesktop/UDisks2/block_devices/dm_2d0");
        assert_eq!(
            udisks_format_args("FAT32", Some("GAMES"), true),
            ("vfat".into(), "{'label': <'GAMES'>, 'erase': <'zero'>, 'mkfs-args': <['-F', '32']>}".into())
        );
        assert_eq!(udisks_format_args("EXT4", Some("it's"), false), ("ext4".into(), "{'label': <'it\\'s'>}".into()));
        assert_eq!(udisks_format_args("NTFS", None, false), ("ntfs".into(), "{}".into()));
    }
}
