//! Maps the interpreter's Windows paths onto the host filesystem. On Unix, drive letters stand for
//! host directories (`C:` is the home directory, `Z:` is `/`), for media (`A:`/`B:`/`D:` the first
//! floppy, portable disk and optical disc, mounted on first use) and for disk images; `SUBST` and
//! `JOIN` change the map for the session. Every component is matched case-insensitively when the
//! exact spelling does not exist. On Windows the paths are native.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use cmd_core::host::{DriveInfo, DriveKind, DriveState};

use crate::media::{Media, Medium, Mounter};

/// One drive letter and what stands behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Drive {
    letter: char,
    kind: DriveKind,
    /// The host directory of its root; `None` while it is not ready.
    root: Option<PathBuf>,
    /// The device a medium or attached image lives on.
    device: Option<PathBuf>,
    /// The image file of an image drive.
    image: Option<PathBuf>,
    /// Set by `CMD_DRIVES` or `SUBST`: never replaced by media found later.
    pinned: bool,
}

/// The drive letters and what they stand for.
pub struct DriveMap {
    drives: RefCell<Vec<Drive>>,
    /// `JOIN`: a drive and the host directory it appears as.
    joins: RefCell<Vec<(char, PathBuf)>>,
    mounter: Box<dyn Mounter>,
    /// Whether using a drive mounts its medium (`MOUNTVOL /N` and `/E`).
    automount: Cell<bool>,
}

/// The letters of the media kinds.
const MEDIA_LETTERS: [(char, DriveKind); 3] =
    [('A', DriveKind::Removable), ('B', DriveKind::Removable), ('D', DriveKind::Optical)];

/// The extensions of disk image files: a `CMD_DRIVES` entry naming one that does not exist yet is
/// an image drive too, for `FORMAT /F:` to create.
const IMAGE_EXTENSIONS: [&str; 6] = ["img", "ima", "vfd", "flp", "dsk", "iso"];

fn is_image_name(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn medium_drive(letter: char, kind: DriveKind, medium: &Medium) -> Drive {
    Drive { letter, kind, root: medium.mount.clone(), device: Some(medium.device.clone()), image: None, pinned: false }
}

fn media_slots(media: &Media) -> [Option<&Medium>; 3] {
    [media.floppy.as_ref(), media.portable.as_ref(), media.optical.as_ref()]
}

impl DriveMap {
    /// The standard drives - `Z:` = `/`, `C:` = `home`, `A:`/`B:`/`D:` = the media - then the
    /// mappings of `CMD_DRIVES` (`C=/home/me/c;A=/home/me/floppy.img`), which add or replace drives;
    /// one naming a regular file is a disk image drive.
    pub fn new(home: Option<&Path>, media: &Media, spec: Option<&str>, mounter: Box<dyn Mounter>) -> Self {
        let fixed = |letter, root: &Path| Drive {
            letter,
            kind: DriveKind::Fixed,
            root: Some(root.to_path_buf()),
            device: None,
            image: None,
            pinned: false,
        };
        let mut drives = vec![fixed('Z', Path::new("/"))];
        drives.extend(home.map(|h| fixed('C', h)));
        for ((letter, kind), medium) in MEDIA_LETTERS.iter().zip(media_slots(media)) {
            drives.extend(medium.map(|m| medium_drive(*letter, *kind, m)));
        }
        for entry in spec.unwrap_or("").split(';').filter(|e| !e.is_empty()) {
            let Some((d, root)) = entry.split_once('=') else { continue };
            let Some(letter) = d.trim().chars().next().filter(char::is_ascii_alphabetic) else { continue };
            let letter = letter.to_ascii_uppercase();
            let root = PathBuf::from(root.trim());
            drives.retain(|d| d.letter != letter);
            drives.push(if root.is_file() || (!root.exists() && is_image_name(&root)) {
                Drive { letter, kind: DriveKind::Image, root: None, device: None, image: Some(root), pinned: true }
            } else {
                Drive { pinned: true, ..fixed(letter, &root) }
            });
        }
        drives.sort_by_key(|d| d.letter);
        Self { drives: RefCell::new(drives), joins: RefCell::new(Vec::new()), mounter, automount: Cell::new(true) }
    }

    fn joined(&self, letter: char) -> bool {
        self.joins.borrow().iter().any(|(l, _)| *l == letter)
    }

    /// The host directory of a ready drive. A joined drive has none: it is only reachable through
    /// the directory it was joined to.
    pub fn root(&self, drive: char) -> Option<PathBuf> {
        let drive = drive.to_ascii_uppercase();
        if self.joined(drive) {
            return None;
        }
        self.drives.borrow().iter().find(|d| d.letter == drive).and_then(|d| d.root.clone())
    }

    /// Whether a drive can be used, mounting its medium (or attaching and mounting its image) when
    /// it is not ready, and looking for a medium plugged in since the last look.
    pub fn state(&self, drive: char) -> DriveState {
        let letter = drive.to_ascii_uppercase();
        if self.joined(letter) {
            return DriveState::Missing;
        }
        let known = self.drives.borrow().iter().any(|d| d.letter == letter);
        if !known || self.root(letter).is_none() {
            self.refresh_media(letter);
        }
        let Some(mut entry) = self.drives.borrow().iter().find(|d| d.letter == letter).cloned() else {
            return DriveState::Missing;
        };
        if entry.root.as_ref().is_some_and(|r| r.is_dir()) {
            return DriveState::Ready;
        }
        let automount = self.automount.get();
        if entry.device.is_none() && automount {
            if let Some(image) = &entry.image {
                entry.device = self.mounter.attach(image);
            }
        }
        if let Some(device) = &entry.device {
            let mounted = self.mounter.mount_point(device);
            entry.root = mounted.or_else(|| automount.then(|| self.mounter.mount(device)).flatten());
        }
        let ready = entry.root.as_ref().is_some_and(|r| r.is_dir());
        self.replace(entry);
        if ready { DriveState::Ready } else { DriveState::NotReady }
    }

    /// Takes up media found now for an unpinned media letter.
    fn refresh_media(&self, letter: char) {
        let Some(slot) = MEDIA_LETTERS.iter().position(|(l, _)| *l == letter) else { return };
        if self.drives.borrow().iter().any(|d| d.letter == letter && d.pinned) {
            return;
        }
        let media = self.mounter.media();
        let mut drives = self.drives.borrow_mut();
        drives.retain(|d| d.letter != letter);
        if let Some(medium) = media_slots(&media)[slot] {
            drives.push(medium_drive(letter, MEDIA_LETTERS[slot].1, medium));
            drives.sort_by_key(|d| d.letter);
        }
    }

    fn replace(&self, entry: Drive) {
        let mut drives = self.drives.borrow_mut();
        if let Some(d) = drives.iter_mut().find(|d| d.letter == entry.letter) {
            *d = entry;
        }
    }

    /// Every drive letter as the domain sees it, without mounting anything.
    pub fn list(&self) -> Vec<DriveInfo> {
        self.drives
            .borrow()
            .iter()
            .filter(|d| !self.joined(d.letter))
            .map(|d| DriveInfo {
                letter: d.letter,
                kind: d.kind,
                state: if d.root.is_some() { DriveState::Ready } else { DriveState::NotReady },
            })
            .collect()
    }

    /// The device behind a drive, if it is a medium or an attached image.
    pub fn device(&self, drive: char) -> Option<PathBuf> {
        let drive = drive.to_ascii_uppercase();
        self.drives.borrow().iter().find(|d| d.letter == drive).and_then(|d| d.device.clone())
    }

    /// The image file behind an image drive.
    pub fn image(&self, drive: char) -> Option<PathBuf> {
        let drive = drive.to_ascii_uppercase();
        self.drives.borrow().iter().find(|d| d.letter == drive).and_then(|d| d.image.clone())
    }

    /// The kind of a drive.
    pub fn kind(&self, drive: char) -> Option<DriveKind> {
        let drive = drive.to_ascii_uppercase();
        self.drives.borrow().iter().find(|d| d.letter == drive).map(|d| d.kind)
    }

    /// Unmounts a drive's medium; it stays, not ready.
    pub fn unmount(&self, drive: char) -> bool {
        let drive = drive.to_ascii_uppercase();
        let Some(mut entry) = self.drives.borrow().iter().find(|d| d.letter == drive).cloned() else { return false };
        let Some(device) = entry.device.clone() else { return false };
        if entry.root.is_some() && !self.mounter.unmount(&device) {
            return false;
        }
        entry.root = None;
        self.replace(entry);
        true
    }

    /// Unmounts an image drive and detaches its loop device, so the image file itself can be
    /// written; the next use attaches it again.
    pub fn detach(&self, drive: char) {
        let drive = drive.to_ascii_uppercase();
        let Some(mut entry) = self.drives.borrow().iter().find(|d| d.letter == drive).cloned() else { return };
        if let Some(device) = entry.device.take() {
            self.mounter.detach(&device);
        }
        entry.root = None;
        self.replace(entry);
    }

    /// Mounts a drive's medium again after [`unmount`](Self::unmount) (or a format).
    pub fn remount(&self, drive: char) -> DriveState {
        self.state(drive)
    }

    /// Removes a drive letter (`MOUNTVOL X: /D`).
    pub fn remove(&self, drive: char) -> bool {
        let drive = drive.to_ascii_uppercase();
        let mut drives = self.drives.borrow_mut();
        let before = drives.len();
        drives.retain(|d| d.letter != drive);
        drives.len() != before
    }

    /// Gives a device (or a mounted directory) a letter (`MOUNTVOL X: volume`).
    pub fn assign(&self, drive: char, device: Option<PathBuf>, root: Option<PathBuf>) {
        let letter = drive.to_ascii_uppercase();
        let mut drives = self.drives.borrow_mut();
        drives.retain(|d| d.letter != letter);
        drives.push(Drive { letter, kind: DriveKind::Removable, root, device, image: None, pinned: true });
        drives.sort_by_key(|d| d.letter);
    }

    /// Whether using a drive mounts its medium from now on.
    pub fn set_automount(&self, on: bool) {
        self.automount.set(on);
    }

    /// Mounts a device somewhere, whatever [`set_automount`](Self::set_automount) says: the caller
    /// asked for this one.
    pub fn mount_device(&self, device: &Path) -> Option<PathBuf> {
        self.mounter.mount_point(device).or_else(|| self.mounter.mount(device))
    }

    /// The device of the EFI system partition.
    pub fn system_partition(&self) -> Option<PathBuf> {
        self.mounter.system_partition()
    }

    /// Removes the letters whose medium is gone (`MOUNTVOL /R`). An image drive stays: its letter
    /// belongs to the image file, not to the loop device it was attached to.
    pub fn remove_stale(&self) {
        self.drives
            .borrow_mut()
            .retain(|d| d.image.is_some() || d.device.as_ref().is_none_or(|device| self.mounter.present(device)));
    }

    /// `SUBST X: dir`: `false` when the letter is taken.
    pub fn substitute(&self, drive: char, root: &Path) -> bool {
        let letter = drive.to_ascii_uppercase();
        let mut drives = self.drives.borrow_mut();
        if drives.iter().any(|d| d.letter == letter) {
            return false;
        }
        drives.push(Drive {
            letter,
            kind: DriveKind::Substituted,
            root: Some(root.to_path_buf()),
            device: None,
            image: None,
            pinned: true,
        });
        drives.sort_by_key(|d| d.letter);
        true
    }

    /// `SUBST X: /D`: `false` when the letter is not substituted.
    pub fn unsubstitute(&self, drive: char) -> bool {
        let letter = drive.to_ascii_uppercase();
        let mut drives = self.drives.borrow_mut();
        let before = drives.len();
        drives.retain(|d| !(d.letter == letter && d.kind == DriveKind::Substituted));
        drives.len() != before
    }

    /// The substituted drives and their host directories.
    pub fn substitutions(&self) -> Vec<(char, PathBuf)> {
        self.drives
            .borrow()
            .iter()
            .filter(|d| d.kind == DriveKind::Substituted)
            .filter_map(|d| Some((d.letter, d.root.clone()?)))
            .collect()
    }

    /// `JOIN X: dir`: drive X appears as the host directory `dir`.
    pub fn join(&self, drive: char, dir: &Path) {
        self.joins.borrow_mut().push((drive.to_ascii_uppercase(), dir.to_path_buf()));
    }

    /// `JOIN X: /D`: `false` when X is not joined.
    pub fn unjoin(&self, drive: char) -> bool {
        let letter = drive.to_ascii_uppercase();
        let mut joins = self.joins.borrow_mut();
        let before = joins.len();
        joins.retain(|(l, _)| *l != letter);
        joins.len() != before
    }

    /// The joined drives and the host directories they appear as.
    pub fn joins(&self) -> Vec<(char, PathBuf)> {
        self.joins.borrow().clone()
    }

    /// A host path below a join directory, redirected into the joined drive.
    fn through_joins(&self, path: PathBuf) -> PathBuf {
        for (letter, dir) in self.joins.borrow().iter() {
            if let Ok(rest) = path.strip_prefix(dir) {
                let root = self.drives.borrow().iter().find(|d| d.letter == *letter).and_then(|d| d.root.clone());
                if let Some(root) = root {
                    return if rest.as_os_str().is_empty() { root } else { root.join(rest) };
                }
            }
        }
        path
    }

    /// Where a Windows path starts on the host: its drive's root, or a UNC share's folder (spec §8),
    /// and the rest of the path below it.
    fn start_of<'a>(&self, win: &'a str) -> Option<(PathBuf, &'a str)> {
        #[cfg(not(windows))]
        if let Some((server, share, rest)) = cmd_core::winpath::split_unc(win) {
            return Some((crate::unc::find(server, share)?, rest));
        }
        let (drive, rest) = cmd_core::winpath::split_drive(win);
        Some((self.root(drive?)?, rest))
    }

    /// `Z:\home\me` → `/home/me` (no case resolution).
    pub fn to_host(&self, win: &str) -> Option<PathBuf> {
        if cfg!(windows) {
            return Some(PathBuf::from(win));
        }
        let (mut path, rest) = self.start_of(win)?;
        for part in rest.split(['\\', '/']).filter(|p| !p.is_empty()) {
            path.push(part);
        }
        Some(self.through_joins(path))
    }

    /// Like [`to_host`](Self::to_host), but each missing component is looked up case-insensitively.
    pub fn resolve(&self, win: &str) -> Option<PathBuf> {
        if cfg!(windows) {
            return Some(PathBuf::from(win));
        }
        let (mut path, rest) = self.start_of(win)?;
        let mut exists = true;
        for part in rest.split(['\\', '/']).filter(|p| !p.is_empty()) {
            path = self.through_joins(path);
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
        Some(self.through_joins(path))
    }

    /// `/home/me` → `Z:\home\me`, using the drive with the longest matching root; a path inside a
    /// joined drive is shown below the directory it was joined to.
    pub fn to_windows(&self, host: &Path) -> String {
        if cfg!(windows) {
            return host.to_string_lossy().into_owned();
        }
        let joined = self.joins.borrow().iter().find_map(|(letter, dir)| {
            let root = self.drives.borrow().iter().find(|d| d.letter == *letter).and_then(|d| d.root.clone())?;
            let rest = host.strip_prefix(&root).ok()?;
            Some(if rest.as_os_str().is_empty() { dir.clone() } else { dir.join(rest) })
        });
        let host = joined.as_deref().unwrap_or(host);
        let drives = self.drives.borrow();
        let best = drives
            .iter()
            .filter(|d| !self.joined(d.letter))
            .filter_map(|d| Some((d.letter, d.root.as_ref()?)))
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
    use crate::media::Nothing;
    use std::cell::Cell;

    fn map(home: Option<&str>, media: &Media, spec: Option<&str>) -> DriveMap {
        DriveMap::new(home.map(Path::new), media, spec, Box::new(Nothing))
    }

    fn scratch(name: &str) -> PathBuf {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        base.canonicalize().unwrap()
    }

    #[test]
    fn drives_map_both_ways() {
        let map = map(None, &Media::default(), Some("C=/home/me/c"));
        assert_eq!(map.to_host("Z:\\usr\\bin"), Some(PathBuf::from("/usr/bin")));
        assert_eq!(map.to_host("c:\\x"), Some(PathBuf::from("/home/me/c/x")));
        assert_eq!(map.to_host("Q:\\x"), None);
        assert_eq!(map.to_windows(Path::new("/home/me/c/sub")), "C:\\sub");
        assert_eq!(map.to_windows(Path::new("/etc")), "Z:\\etc");
        assert_eq!(map.to_windows(Path::new("/")), "Z:\\");
    }

    #[test]
    fn missing_components_resolve_case_insensitively() {
        let base = scratch("drives");
        std::fs::create_dir_all(base.join("MixedCase")).unwrap();
        std::fs::write(base.join("MixedCase").join("File.TXT"), b"x").unwrap();
        let map = map(None, &Media::default(), None);
        let win = format!("{}\\mixedcase\\file.txt", map.to_windows(&base));
        // A case-insensitive filesystem (macOS) accepts the given spelling as it is; either way the
        // resolved path must reach the file.
        use std::os::unix::fs::MetadataExt;
        let resolved = map.resolve(&win).unwrap();
        let expected = base.join("MixedCase").join("File.TXT");
        assert_eq!(std::fs::metadata(resolved).unwrap().ino(), std::fs::metadata(expected).unwrap().ino());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn home_is_c_and_media_take_a_b_d() {
        let media = Media {
            floppy: Some(Medium::mounted("/dev/fd0", "/media/fd")),
            portable: Some(Medium::mounted("/dev/sdb1", "/run/media/me/STICK")),
            optical: Some(Medium::mounted("/dev/sr0", "/run/media/me/DISC")),
        };
        let map = map(Some("/home/me"), &media, None);
        assert_eq!(map.to_host("C:\\docs"), Some(PathBuf::from("/home/me/docs")));
        assert_eq!(map.to_windows(Path::new("/home/me/docs")), "C:\\docs");
        assert_eq!(map.to_windows(Path::new("/home")), "Z:\\home");
        assert_eq!(map.to_host("A:\\x"), Some(PathBuf::from("/media/fd/x")));
        assert_eq!(map.to_host("B:\\"), Some(PathBuf::from("/run/media/me/STICK")));
        assert_eq!(map.to_host("D:\\setup.exe"), Some(PathBuf::from("/run/media/me/DISC/setup.exe")));
        assert_eq!(map.device('b'), Some(PathBuf::from("/dev/sdb1")));
        let none = self::map(Some("/home/me"), &Media::default(), Some("D=/mnt/data"));
        assert_eq!(none.to_host("A:\\x"), None);
        assert_eq!(none.to_host("D:\\x"), Some(PathBuf::from("/mnt/data/x")));
    }

    /// Mounts whatever it is asked to into one directory, and counts.
    struct FakeMounter {
        at: PathBuf,
        mounts: Cell<u32>,
        media: Media,
    }

    impl FakeMounter {
        /// A stick in B: that nobody mounted, and a drive map that mounts it at `at`.
        fn with_stick(at: &Path) -> DriveMap {
            let media = Media { portable: Some(Medium::unmounted("/dev/sdb1")), ..Default::default() };
            let mounter = FakeMounter { at: at.into(), mounts: Cell::new(0), media: media.clone() };
            DriveMap::new(None, &media, None, Box::new(mounter))
        }
    }

    impl Mounter for FakeMounter {
        fn media(&self) -> Media {
            self.media.clone()
        }
        fn mount_point(&self, _device: &Path) -> Option<PathBuf> {
            None
        }
        fn mount(&self, device: &Path) -> Option<PathBuf> {
            self.mounts.set(self.mounts.get() + 1);
            (device != Path::new("/dev/empty")).then(|| self.at.clone())
        }
        fn attach(&self, _image: &Path) -> Option<PathBuf> {
            Some("/dev/loop7".into())
        }
        fn unmount(&self, _device: &Path) -> bool {
            true
        }
        fn present(&self, device: &Path) -> bool {
            device != Path::new("/dev/gone")
        }
        fn system_partition(&self) -> Option<PathBuf> {
            Some("/dev/sda1".into())
        }
    }

    // Given a stick nobody mounted, when automounting is off, B: is not ready and nothing gets
    // mounted; switched on again, the next use mounts it. A device asked for by name always mounts.
    #[test]
    fn automounting_can_be_switched_off() {
        let at = scratch("automount");
        let map = FakeMounter::with_stick(&at);
        map.set_automount(false);
        assert_eq!(map.state('B'), DriveState::NotReady);
        assert_eq!(map.to_host("B:\\x"), None);
        assert_eq!(map.mount_device(&map.system_partition().unwrap()), Some(at.clone()));
        map.set_automount(true);
        assert_eq!(map.state('B'), DriveState::Ready);
        std::fs::remove_dir_all(&at).unwrap();
    }

    // Given B: on a stick that was pulled out and E: on one that is still there, only B: goes.
    #[test]
    fn letters_of_vanished_media_are_removed() {
        let at = scratch("stale");
        let map = FakeMounter::with_stick(&at);
        map.assign('B', Some("/dev/gone".into()), Some(at.join("gone")));
        map.assign('E', Some("/dev/sdc1".into()), Some(at.clone()));
        map.remove_stale();
        assert_eq!(map.kind('B'), None);
        assert_eq!(map.kind('E'), Some(DriveKind::Removable));
        assert_eq!(map.kind('Z'), Some(DriveKind::Fixed));
        std::fs::remove_dir_all(&at).unwrap();
    }

    // Given a stick nobody mounted, when a script first uses B:, the drive mounts it and is ready;
    // an empty disc drive stays not ready, and an unknown letter is missing.
    #[test]
    fn unmounted_media_are_mounted_on_first_use() {
        let at = scratch("mounted");
        let media = Media {
            floppy: None,
            portable: Some(Medium::unmounted("/dev/sdb1")),
            optical: Some(Medium::unmounted("/dev/empty")),
        };
        let mounter = FakeMounter { at: at.clone(), mounts: Cell::new(0), media: media.clone() };
        let map = DriveMap::new(None, &media, None, Box::new(mounter));
        assert_eq!(map.to_host("B:\\x"), None);
        assert_eq!(map.state('b'), DriveState::Ready);
        assert_eq!(map.to_host("B:\\x"), Some(at.join("x")));
        assert_eq!(map.state('D'), DriveState::NotReady);
        assert_eq!(map.state('Q'), DriveState::Missing);
        assert!(map.unmount('B'));
        assert_eq!(map.to_host("B:\\x"), None);
        assert_eq!(map.remount('B'), DriveState::Ready);
        std::fs::remove_dir_all(&at).unwrap();
    }

    // Given CMD_DRIVES naming a floppy image that does not exist yet, A: is an image drive that
    // FORMAT can create; a missing path without an image extension stays a folder mapping.
    #[test]
    fn a_missing_image_file_is_still_an_image_drive() {
        let at = scratch("images");
        let spec = format!("A={};E={}", at.join("new.IMG").display(), at.join("dir").display());
        let map = map(None, &Media::default(), Some(&spec));
        assert_eq!(map.kind('A'), Some(DriveKind::Image));
        assert_eq!(map.image('A'), Some(at.join("new.IMG")));
        assert_eq!(map.kind('E'), Some(DriveKind::Fixed));
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn an_image_drive_is_attached_then_mounted() {
        let base = scratch("image");
        let image = base.join("floppy.img");
        std::fs::write(&image, [0u8; 512]).unwrap();
        let mounter = FakeMounter { at: base.clone(), mounts: Cell::new(0), media: Media::default() };
        let map = DriveMap::new(None, &Media::default(), Some(&format!("A={}", image.display())), Box::new(mounter));
        assert_eq!(map.kind('A'), Some(DriveKind::Image));
        assert_eq!(map.image('A'), Some(image.clone()));
        assert_eq!(map.state('A'), DriveState::Ready);
        assert_eq!(map.device('A'), Some(PathBuf::from("/dev/loop7")));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn subst_adds_a_letter_for_the_session() {
        let map = map(Some("/home/me"), &Media::default(), None);
        assert!(map.substitute('x', Path::new("/home/me/proj")));
        assert!(!map.substitute('C', Path::new("/tmp")));
        assert_eq!(map.to_host("X:\\src"), Some(PathBuf::from("/home/me/proj/src")));
        assert_eq!(map.substitutions(), vec![('X', PathBuf::from("/home/me/proj"))]);
        assert!(!map.unsubstitute('C'));
        assert!(map.unsubstitute('X'));
        assert_eq!(map.to_host("X:\\src"), None);
    }

    // Given A: joined to C:\FLOPPY, the floppy's files appear below C:\FLOPPY and A: is gone.
    #[test]
    fn join_shows_a_drive_as_a_directory() {
        let media = Media { floppy: Some(Medium::mounted("/dev/fd0", "/media/fd")), ..Default::default() };
        let map = map(Some("/home/me"), &media, None);
        map.join('a', Path::new("/home/me/FLOPPY"));
        assert_eq!(map.to_host("C:\\FLOPPY\\GAME.EXE"), Some(PathBuf::from("/media/fd/GAME.EXE")));
        assert_eq!(map.to_host("C:\\FLOPPY"), Some(PathBuf::from("/media/fd")));
        assert_eq!(map.to_host("A:\\GAME.EXE"), None);
        assert_eq!(map.state('A'), DriveState::Missing);
        assert_eq!(map.to_windows(Path::new("/media/fd/GAME.EXE")), "C:\\FLOPPY\\GAME.EXE");
        assert!(map.unjoin('A'));
        assert_eq!(map.to_host("A:\\GAME.EXE"), Some(PathBuf::from("/media/fd/GAME.EXE")));
    }
}
