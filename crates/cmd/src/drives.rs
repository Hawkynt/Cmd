//! Maps the interpreter's Windows paths onto the host filesystem. On Unix, drive letters stand for
//! host directories (`Z:` is `/` unless configured otherwise) and every component is matched
//! case-insensitively when the exact spelling does not exist. On Windows the paths are native.

use std::path::{Path, PathBuf};

/// The drive letters and the host directories they stand for.
#[derive(Clone, Debug)]
pub struct DriveMap {
    drives: Vec<(char, PathBuf)>,
}

impl DriveMap {
    /// `Z:` = `/`, plus the mappings of `CMD_DRIVES` (`C=/home/me/c;D=/mnt/data`).
    pub fn from_env(spec: Option<&str>) -> Self {
        let mut drives = vec![('Z', PathBuf::from("/"))];
        for entry in spec.unwrap_or("").split(';').filter(|e| !e.is_empty()) {
            if let Some((d, root)) = entry.split_once('=') {
                if let Some(letter) = d.trim().chars().next().filter(char::is_ascii_alphabetic) {
                    let letter = letter.to_ascii_uppercase();
                    drives.retain(|(l, _)| *l != letter);
                    drives.push((letter, PathBuf::from(root.trim())));
                }
            }
        }
        Self { drives }
    }

    /// The host directory of a drive.
    pub fn root(&self, drive: char) -> Option<&Path> {
        let drive = drive.to_ascii_uppercase();
        self.drives.iter().find(|(l, _)| *l == drive).map(|(_, p)| p.as_path())
    }

    /// `Z:\home\me` → `/home/me` (no case resolution).
    pub fn to_host(&self, win: &str) -> Option<PathBuf> {
        if cfg!(windows) {
            return Some(PathBuf::from(win));
        }
        let (drive, rest) = cmd_core::winpath::split_drive(win);
        let mut path = self.root(drive?)?.to_path_buf();
        for part in rest.split(['\\', '/']).filter(|p| !p.is_empty()) {
            path.push(part);
        }
        Some(path)
    }

    /// Like [`to_host`](Self::to_host), but each missing component is looked up case-insensitively.
    pub fn resolve(&self, win: &str) -> Option<PathBuf> {
        if cfg!(windows) {
            return Some(PathBuf::from(win));
        }
        let (drive, rest) = cmd_core::winpath::split_drive(win);
        let mut path = self.root(drive?)?.to_path_buf();
        let mut exists = true;
        for part in rest.split(['\\', '/']).filter(|p| !p.is_empty()) {
            let exact = path.join(part);
            if !exists || exact.symlink_metadata().is_ok() {
                exists = exists && exact.symlink_metadata().is_ok();
                path = exact;
                continue;
            }
            let lower = part.to_lowercase();
            let found = std::fs::read_dir(&path).ok().and_then(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.file_name())
                    .find(|n| n.to_string_lossy().to_lowercase() == lower)
            });
            match found {
                Some(name) => path.push(name),
                None => {
                    exists = false;
                    path = exact;
                }
            }
        }
        Some(path)
    }

    /// `/home/me` → `Z:\home\me`, using the drive with the longest matching root.
    pub fn to_windows(&self, host: &Path) -> String {
        if cfg!(windows) {
            return host.to_string_lossy().into_owned();
        }
        let best = self
            .drives
            .iter()
            .filter(|(_, root)| host.starts_with(root))
            .max_by_key(|(_, root)| root.components().count());
        match best {
            Some((letter, root)) => {
                let rest = host.strip_prefix(root).unwrap_or(host);
                let parts: Vec<String> =
                    rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                format!("{letter}:\\{}", parts.join("\\"))
            }
            None => format!("Z:\\{}", host.to_string_lossy().trim_start_matches('/').replace('/', "\\")),
        }
    }

    #[cfg(not(windows))]
    /// True when `text` starts like an absolute path on a mapped drive (`X:\` or `X:/`).
    pub fn is_mapped_absolute(&self, text: &str) -> bool {
        let b = text.as_bytes();
        b.len() >= 3 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && self.root(b[0] as char).is_some()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn drives_map_both_ways() {
        let map = DriveMap::from_env(Some("C=/home/me/c"));
        assert_eq!(map.to_host("Z:\\usr\\bin"), Some(PathBuf::from("/usr/bin")));
        assert_eq!(map.to_host("c:\\x"), Some(PathBuf::from("/home/me/c/x")));
        assert_eq!(map.to_host("Q:\\x"), None);
        assert_eq!(map.to_windows(Path::new("/home/me/c/sub")), "C:\\sub");
        assert_eq!(map.to_windows(Path::new("/etc")), "Z:\\etc");
        assert_eq!(map.to_windows(Path::new("/")), "Z:\\");
    }

    #[test]
    fn missing_components_resolve_case_insensitively() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("drives-{}", std::process::id()));
        let base = {
            std::fs::create_dir_all(&base).unwrap();
            base.canonicalize().unwrap()
        };
        std::fs::create_dir_all(base.join("MixedCase")).unwrap();
        std::fs::write(base.join("MixedCase").join("File.TXT"), b"x").unwrap();
        let map = DriveMap::from_env(None);
        let win = format!("{}\\mixedcase\\file.txt", map.to_windows(&base));
        // A case-insensitive filesystem (macOS) accepts the given spelling as it is; either way the
        // resolved path must reach the file.
        use std::os::unix::fs::MetadataExt;
        let resolved = map.resolve(&win).unwrap();
        let expected = base.join("MixedCase").join("File.TXT");
        assert_eq!(std::fs::metadata(resolved).unwrap().ino(), std::fs::metadata(expected).unwrap().ino());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
