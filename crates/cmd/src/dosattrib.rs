//! DOS attributes on Unix, where Wine and Samba keep them: the `user.DOSATTRIB` extended attribute,
//! as Wine writes it - `0x` and the attribute bits in hex (hidden 0x2, system 0x4, archive 0x20).
//! Read-only is the write permission. Without the attribute a file is archive and nothing else, a
//! directory nothing, and a name starting with a dot is hidden. Linux and macOS; Windows has the
//! real attributes (the same bits), and elsewhere attributes are derived and cannot be set beyond
//! read-only.

use std::io;
use std::path::Path;

use cmd_core::host::Attributes;

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const ARCHIVE: u32 = 0x20;
#[cfg(windows)]
const READONLY: u32 = 0x1;
// Unused where no extended attributes are kept (Windows has real attributes, the BSDs differ).
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
const NAME: &str = "user.DOSATTRIB";

/// The bits of a `user.DOSATTRIB` value: Wine's `0x22`, or plain decimal.
pub fn parse(value: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(value).ok()?.trim_end_matches('\0').trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// The value written for the hidden, system and archive bits.
pub fn format(attributes: &Attributes) -> String {
    let bits = (attributes.hidden as u32 * HIDDEN)
        | (attributes.system as u32 * SYSTEM)
        | (attributes.archive as u32 * ARCHIVE);
    format!("0x{bits:x}")
}

/// Hidden, system and archive of a file: from the extended attribute when it has one.
pub fn read(path: &Path, is_dir: bool) -> (bool, bool, bool) {
    let dotted = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    match get(path).and_then(|v| parse(&v)) {
        Some(bits) => (bits & HIDDEN != 0, bits & SYSTEM != 0, bits & ARCHIVE != 0),
        None => (dotted, false, !is_dir),
    }
}

/// Sets all four attributes.
#[cfg(windows)]
pub fn write(path: &Path, attributes: &Attributes) -> io::Result<()> {
    // One call for all four: std's set_permissions would put back the attributes it read before.
    let bits = parse(format(attributes).as_bytes()).unwrap_or(0) | (attributes.readonly as u32 * READONLY);
    set_attributes(path, bits)
}

/// Sets all four attributes.
#[cfg(not(windows))]
pub fn write(path: &Path, attributes: &Attributes) -> io::Result<()> {
    let meta = std::fs::metadata(path)?;
    let mut permissions = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = permissions.mode();
        // Read-only takes every write bit; clearing it gives the owner's back.
        permissions.set_mode(if attributes.readonly { mode & !0o222 } else { mode | 0o200 });
    }
    // Linux writes `user.*` attributes only on a writable file: the extended attribute goes on
    // before the file turns read-only, and after it stops being so.
    if attributes.readonly {
        set(path, &format(attributes))?;
        std::fs::set_permissions(path, permissions)
    } else {
        std::fs::set_permissions(path, permissions)?;
        set(path, &format(attributes))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn get(path: &Path) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let n = std::ffi::CString::new(NAME).ok()?;
    let mut buf = [0u8; 64];
    // SAFETY: valid NUL-terminated strings and a buffer of the given length.
    #[cfg(target_os = "linux")]
    let len = unsafe { libc::getxattr(p.as_ptr(), n.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    // SAFETY: as above; macOS adds a position (0) and options (0: follow links).
    #[cfg(target_os = "macos")]
    let len = unsafe { libc::getxattr(p.as_ptr(), n.as_ptr(), buf.as_mut_ptr().cast(), buf.len(), 0, 0) };
    (len > 0).then(|| buf[..len as usize].to_vec())
}

#[cfg(windows)]
fn get(path: &Path) -> Option<Vec<u8>> {
    use std::os::windows::fs::MetadataExt;
    let bits = std::fs::metadata(path).ok()?.file_attributes() & (HIDDEN | SYSTEM | ARCHIVE);
    Some(format!("0x{bits:x}").into_bytes())
}

/// The file's attributes become `bits` (`FILE_ATTRIBUTE_*`; none is `FILE_ATTRIBUTE_NORMAL`).
#[cfg(windows)]
fn set_attributes(path: &Path, bits: u32) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const NORMAL: u32 = 0x80;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileAttributesW(name: *const u16, attributes: u32) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated wide path that outlives the call.
    let ok = unsafe { SetFileAttributesW(wide.as_ptr(), if bits == 0 { NORMAL } else { bits }) };
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn get(_path: &Path) -> Option<Vec<u8>> {
    None
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn set(path: &Path, value: &str) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let n = std::ffi::CString::new(NAME)?;
    // SAFETY: valid NUL-terminated strings and a value buffer of the given length.
    #[cfg(target_os = "linux")]
    let rc = unsafe { libc::setxattr(p.as_ptr(), n.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
    // SAFETY: as above; macOS adds a position (0) and options (0).
    #[cfg(target_os = "macos")]
    let rc = unsafe { libc::setxattr(p.as_ptr(), n.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) };
    if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn set(_path: &Path, value: &str) -> io::Result<()> {
    // Only read-only can be kept here; the other bits are ignored unless something is asked of them.
    if parse(value.as_bytes()).unwrap_or(0) & (HIDDEN | SYSTEM) != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_and_write_as_wine_does() {
        assert_eq!(parse(b"0x22"), Some(0x22));
        assert_eq!(parse(b"0x2\0"), Some(0x2));
        assert_eq!(parse(b"32"), Some(32));
        assert_eq!(parse(b"junk"), None);
        let a = Attributes { readonly: true, hidden: true, system: false, archive: true };
        assert_eq!(format(&a), "0x22");
    }

    // Given a plain file, when it becomes hidden and read-only and then plain again, both changes
    // stick: the attribute is written while the file can still be written.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn hidden_and_read_only_can_be_set_together() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/test-tmp/dosattrib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plain.txt");
        std::fs::write(&file, "x").unwrap();
        let hidden = Attributes { readonly: true, hidden: true, system: false, archive: false };
        write(&file, &hidden).unwrap();
        assert_eq!(read(&file, false), (true, false, false));
        assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
        let plain = Attributes { readonly: false, hidden: false, system: false, archive: true };
        write(&file, &plain).unwrap();
        assert_eq!(read(&file, false), (false, false, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
