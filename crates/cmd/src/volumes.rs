//! What the host knows about the file systems behind drives: size and free space (statvfs), label
//! and UUID (`/dev/disk/by-label`, `/dev/disk/by-uuid`), type (`/proc/mounts`), and how to set a
//! label (`fatlabel`, `exfatlabel`, `ntfslabel`, `e2label`).

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use cmd_core::host::VolumeInfo;

use crate::media::{MountEntry, mounts};

/// `/dev/disk/by-label` escapes a blank as `\x20` (udev's `\xHH`).
pub fn unescape_udev(name: &str) -> String {
    let b = name.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'x') && i + 3 < b.len() {
            if let Ok(byte) = u8::from_str_radix(&name[i + 2..i + 4], 16) {
                out.push(byte);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The name in a `/dev/disk/by-*` directory whose link points at `device`.
fn by(kind: &str, device: &Path) -> Option<String> {
    let entries = std::fs::read_dir(Path::new("/dev/disk").join(kind)).ok()?;
    entries.filter_map(Result::ok).find_map(|e| {
        let target = std::fs::canonicalize(e.path()).ok()?;
        (target == device).then(|| unescape_udev(&e.file_name().to_string_lossy()))
    })
}

/// A UUID's hex digits, as the `XXXX-XXXX` serial cmd shows: the first eight of them.
pub fn serial_of(uuid: &str) -> Option<u32> {
    let hex: String = uuid.chars().filter(char::is_ascii_hexdigit).take(8).collect();
    (hex.len() == 8).then(|| u32::from_str_radix(&hex, 16).ok()).flatten()
}

/// A UUID (or a FAT serial, `ABCD-1234`) in the GUID form of a Windows volume name: its hex digits,
/// lower case, padded with zeros to 32 and grouped 8-4-4-4-12.
pub fn guid_of(uuid: &str) -> String {
    let mut hex: String =
        uuid.chars().filter(char::is_ascii_hexdigit).map(|c| c.to_ascii_lowercase()).take(32).collect();
    while hex.len() < 32 {
        hex.push('0');
    }
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// The Windows name of a Linux file system type.
pub fn windows_fs_name(fs_type: &str, total: u64) -> String {
    match fs_type {
        "vfat" | "msdos" if total > 2 << 30 => "FAT32".into(),
        "vfat" | "msdos" => "FAT".into(),
        "exfat" => "exFAT".into(),
        "ntfs" | "ntfs3" | "fuseblk" => "NTFS".into(),
        "iso9660" => "CDFS".into(),
        "udf" => "UDF".into(),
        other => other.into(),
    }
}

/// The mount a host path lives on: the entry with the longest matching mount point.
pub fn mount_of(path: &Path, table: &[MountEntry]) -> Option<MountEntry> {
    table.iter().filter(|m| path.starts_with(&m.target)).max_by_key(|m| m.target.components().count()).cloned()
}

/// The canonical device of a mount's source, when it is a device.
pub fn device_of(entry: &MountEntry) -> Option<PathBuf> {
    entry
        .source
        .starts_with("/dev/")
        .then(|| std::fs::canonicalize(&entry.source).unwrap_or_else(|_| entry.source.clone().into()))
}

/// The UUID of a device.
pub fn uuid_of(device: &Path) -> Option<String> {
    by("by-uuid", device)
}

#[cfg(unix)]
fn statvfs(path: &Path) -> Option<(u64, u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `s` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let unit = s.f_frsize as u64;
    #[allow(clippy::unnecessary_cast)]
    Some((s.f_blocks as u64 * unit, s.f_bavail as u64 * unit, unit, s.f_fsid as u64))
}

#[cfg(not(unix))]
fn statvfs(_path: &Path) -> Option<(u64, u64, u64, u64)> {
    None
}

/// The volume a ready drive's root lives on.
pub fn volume_at(root: &Path) -> Option<VolumeInfo> {
    let (total, free, cluster, fsid) = statvfs(root)?;
    let table = mounts();
    let entry = mount_of(&std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()), &table);
    let device = entry.as_ref().and_then(device_of);
    let uuid = device.as_deref().and_then(uuid_of);
    Some(VolumeInfo {
        label: device.as_deref().and_then(|d| by("by-label", d)),
        serial: uuid.as_deref().and_then(serial_of).unwrap_or(fsid as u32),
        file_system: entry.map(|e| windows_fs_name(&e.fs_type, total)).unwrap_or_default(),
        total,
        free,
        cluster,
    })
}

/// Sets a volume label with the tool of its file system. An empty label removes it.
pub fn set_label(device: &Path, fs_type: &str, label: &str) -> io::Result<()> {
    let dev = device.to_string_lossy().into_owned();
    let (tool, args): (&str, Vec<String>) = match fs_type {
        "vfat" | "msdos" if label.is_empty() => ("fatlabel", vec!["-r".into(), dev]),
        "vfat" | "msdos" => ("fatlabel", vec![dev, label.into()]),
        "exfat" => ("exfatlabel", vec![dev, label.into()]),
        "ntfs" | "ntfs3" | "fuseblk" => ("ntfslabel", vec![dev, label.into()]),
        "ext2" | "ext3" | "ext4" => ("e2label", vec![dev, label.into()]),
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    let out = Command::new(tool).args(&args).output()?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr).to_lowercase();
    Err(if err.contains("permission") || err.contains("denied") || err.contains("not permitted") {
        io::ErrorKind::PermissionDenied.into()
    } else {
        io::Error::other(err.trim().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::parse_mounts;

    #[test]
    fn serials_and_guids_come_from_uuids() {
        assert_eq!(serial_of("1A2B-3C4D"), Some(0x1A2B_3C4D));
        assert_eq!(serial_of("d7a3caa6-1111-2222-3333-444455556666"), Some(0xd7a3_caa6));
        assert_eq!(serial_of("AB"), None);
        assert_eq!(guid_of("1A2B-3C4D"), "1a2b3c4d-0000-0000-0000-000000000000");
        assert_eq!(guid_of("d7a3caa6-1111-2222-3333-444455556666"), "d7a3caa6-1111-2222-3333-444455556666");
    }

    #[test]
    fn labels_and_types_read_as_windows_names() {
        assert_eq!(unescape_udev("MY\\x20STICK"), "MY STICK");
        assert_eq!(windows_fs_name("vfat", 1 << 30), "FAT");
        assert_eq!(windows_fs_name("vfat", 16 << 30), "FAT32");
        assert_eq!(windows_fs_name("ntfs3", 0), "NTFS");
        assert_eq!(windows_fs_name("ext4", 0), "ext4");
    }

    #[test]
    fn a_path_lives_on_the_longest_matching_mount() {
        let table =
            parse_mounts("/dev/a / ext4 rw 0 0\n/dev/b /boot vfat rw 0 0\n/dev/c /run/media/me/S exfat rw 0 0\n");
        assert_eq!(mount_of(Path::new("/boot/efi"), &table).unwrap().source, "/dev/b");
        assert_eq!(mount_of(Path::new("/home/me"), &table).unwrap().source, "/dev/a");
        assert_eq!(mount_of(Path::new("/run/media/me/S/x"), &table).unwrap().fs_type, "exfat");
    }
}
