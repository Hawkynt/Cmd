//! Where a UNC share (`\\server\share`) lives on a Unix host (spec §8, "UNC paths"): an explicit
//! `CMD_UNC` mapping, a CIFS mount of `//server/share`, or a GVFS mount of `smb://server/share`
//! (mounted with `gio mount` when it is not, without asking for a password).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::media::MountEntry;

/// `\\server\share` → its host folder on this machine. A share once found is remembered, and so
/// is a share `gio mount` could not mount, so the slow attempt is not repeated for every path.
pub fn find(server: &str, share: &str) -> Option<PathBuf> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let key = format!("{server}\\{share}").to_lowercase();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(found) = known.lock().ok()?.get(&key) {
        return found.clone();
    }
    let mapping = std::env::var("CMD_UNC").ok();
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    let gvfs = PathBuf::from(format!("/run/user/{uid}/gvfs"));
    let tried = std::cell::Cell::new(false);
    let found = locate(server, share, mapping.as_deref(), &crate::media::mounts(), Some(&gvfs), |url| {
        tried.set(true);
        // No terminal for gio: a share that needs a password fails instead of asking.
        Command::new("gio")
            .args(["mount", url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    if found.is_some() || tried.get() {
        known.lock().ok()?.insert(key, found.clone());
    }
    found
}

/// `\\server\share` → its host folder, trying the mapping, the mounts and GVFS in that order.
/// `gvfs` is the user's GVFS folder (`/run/user/<uid>/gvfs`); `mount` mounts `smb://server/share`
/// there and tells whether it worked.
pub fn locate(
    server: &str,
    share: &str,
    mapping: Option<&str>,
    mounts: &[MountEntry],
    gvfs: Option<&Path>,
    mount: impl Fn(&str) -> bool,
) -> Option<PathBuf> {
    if let Some(found) = mapping.and_then(|m| mapped(server, share, m)) {
        return Some(found);
    }
    let source = format!("//{server}/{share}");
    if let Some(m) = mounts
        .iter()
        .find(|m| matches!(m.fs_type.as_str(), "cifs" | "smb3" | "smbfs") && m.source.eq_ignore_ascii_case(&source))
    {
        return Some(m.target.clone());
    }
    let gvfs = gvfs?;
    if let Some(found) = in_gvfs(server, share, gvfs) {
        return Some(found);
    }
    if mount(&format!("smb://{server}/{share}")) { in_gvfs(server, share, gvfs) } else { None }
}

/// `CMD_UNC="\\server\share=/mnt/share;…"`.
fn mapped(server: &str, share: &str, mapping: &str) -> Option<PathBuf> {
    let wanted = format!("\\\\{server}\\{share}");
    mapping.split(';').filter_map(|entry| entry.split_once('=')).find_map(|(unc, dir)| {
        let unc = unc.trim().trim_end_matches(['\\', '/']).replace('/', "\\");
        unc.eq_ignore_ascii_case(&wanted).then(|| PathBuf::from(dir.trim()))
    })
}

/// GVFS names a share's folder `smb-share:server=x,share=y` (in lower case on current versions).
fn in_gvfs(server: &str, share: &str, gvfs: &Path) -> Option<PathBuf> {
    let wanted = format!("smb-share:server={server},share={share}").to_lowercase();
    std::fs::read_dir(gvfs)
        .ok()?
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().to_lowercase() == wanted)
        .map(|e| e.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(source: &str, target: &str, fs_type: &str) -> MountEntry {
        MountEntry { source: source.into(), target: target.into(), fs_type: fs_type.into() }
    }

    #[test]
    fn the_mapping_wins_and_compares_case_insensitively() {
        let m = r"\\other\x=/nowhere;\\Files\Deploy=/mnt/deploy";
        let found = locate("files", "deploy", Some(m), &[], None, |_| false);
        assert_eq!(found, Some(PathBuf::from("/mnt/deploy")));
    }

    #[test]
    fn a_cifs_mount_is_found() {
        let mounts = [mount("//files/deploy", "/mnt/d", "cifs"), mount("/dev/sda1", "/", "ext4")];
        assert_eq!(locate("FILES", "Deploy", None, &mounts, None, |_| false), Some(PathBuf::from("/mnt/d")));
    }

    #[test]
    fn gvfs_is_used_and_mounted_on_demand() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("unc-gvfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let share = base.join("smb-share:server=files,share=deploy");
        let mounted = std::cell::Cell::new(false);
        let found = locate("files", "deploy", None, &[], Some(&base), |url| {
            assert_eq!(url, "smb://files/deploy");
            std::fs::create_dir_all(&share).unwrap();
            mounted.set(true);
            true
        });
        assert!(mounted.get());
        assert_eq!(found, Some(share.clone()));
        assert_eq!(locate("Files", "DEPLOY", None, &[], Some(&base), |_| false), Some(share));
        assert_eq!(locate("nohost", "x", None, &[], Some(&base), |_| false), None);
    }
}
