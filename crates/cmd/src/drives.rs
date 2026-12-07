//! Maps the interpreter's Windows paths onto the host filesystem. On Unix, drive letters stand for
//! host directories (`C:` is the home directory, `Z:` is `/`, `A:`/`B:`/`D:` the first mounted
//! floppy, portable disk and optical disc) and every component is matched case-insensitively when
//! the exact spelling does not exist. On Windows the paths are native.

use std::path::{Path, PathBuf};

/// The drive letters and the host directories they stand for.
#[derive(Clone, Debug)]
pub struct DriveMap {
    drives: Vec<(char, PathBuf)>,
}

/// The mount points of the first mounted medium of each kind the host has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    /// `A:` - a floppy disk.
    pub floppy: Option<PathBuf>,
    /// `B:` - a portable disk: USB stick or disk, SD card, anything the kernel calls removable.
    pub portable: Option<PathBuf>,
    /// `D:` - an optical disc.
    pub optical: Option<PathBuf>,
}

impl DriveMap {
    /// The standard drives - `Z:` = `/`, `C:` = `home`, `A:`/`B:`/`D:` = the media - then the
    /// mappings of `CMD_DRIVES` (`C=/home/me/c;D=/mnt/data`), which add or replace drives.
    pub fn new(home: Option<&Path>, media: &Media, spec: Option<&str>) -> Self {
        let mut drives = vec![('Z', PathBuf::from("/"))];
        let standard = [
            ('C', home),
            ('A', media.floppy.as_deref()),
            ('B', media.portable.as_deref()),
            ('D', media.optical.as_deref()),
        ];
        drives.extend(standard.into_iter().filter_map(|(l, p)| Some((l, p?.to_path_buf()))));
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

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// A block device as the kernel describes it under `/sys/block`.
#[derive(Clone, Debug, Default)]
pub struct BlockDevice {
    /// `sdb`, `sr0`, `fd0`, `mmcblk0`.
    pub name: String,
    /// `removable` is 1.
    pub removable: bool,
    /// The device hangs off a USB bus.
    pub usb: bool,
    /// An MMC device whose `device/type` is `SD` (eMMC soldered to the board says `MMC`).
    pub sd_card: bool,
    /// Size in 512-byte sectors.
    pub sectors: u64,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Floppy,
    Portable,
    Optical,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// The largest floppy format, 2.88 MB, in 512-byte sectors: a removable disk no larger is a floppy
/// (a USB floppy drive shows up as an ordinary SCSI disk).
const FLOPPY_SECTORS: u64 = 5760;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl BlockDevice {
    fn kind(&self) -> Option<Kind> {
        let n = self.name.as_str();
        if n.starts_with("fd") {
            return Some(Kind::Floppy);
        }
        if n.starts_with("sr") {
            return Some(Kind::Optical);
        }
        if ["loop", "ram", "zram", "dm-", "md"].iter().any(|p| n.starts_with(p)) {
            return None;
        }
        if !(self.removable || self.usb || self.sd_card) {
            return None;
        }
        if self.sectors > 0 && self.sectors <= FLOPPY_SECTORS {
            return Some(Kind::Floppy);
        }
        Some(Kind::Portable)
    }

    /// `/dev/sdb1` and `/dev/mmcblk0p1` belong to `sdb` and `mmcblk0`; `/dev/sdb` to itself.
    fn holds(&self, source: &str) -> bool {
        let Some(base) = source.strip_prefix("/dev/") else { return false };
        let Some(rest) = base.strip_prefix(self.name.as_str()) else { return false };
        let digits =
            rest.strip_prefix('p').filter(|_| self.name.ends_with(|c: char| c.is_ascii_digit())).unwrap_or(rest);
        rest.is_empty() || (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// `/proc/mounts` escapes blank, tab, newline and backslash in a path as `\040`, `\011`, `\012`, `\134`.
fn unescape_mount(field: &str) -> String {
    let b = field.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// The media of a Linux host: the first device of each kind (by name) that has a mounted partition,
/// at the first mount point listed for it.
pub fn linux_media(devices: &[BlockDevice], mounts: &str) -> Media {
    let mut sorted: Vec<&BlockDevice> = devices.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mount_of = |dev: &BlockDevice| {
        mounts.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            let (source, target) = (fields.next()?, fields.next()?);
            dev.holds(source).then(|| PathBuf::from(unescape_mount(target)))
        })
    };
    let first = |kind: Kind| sorted.iter().filter(|d| d.kind() == Some(kind)).find_map(|d| mount_of(d));
    Media { floppy: first(Kind::Floppy), portable: first(Kind::Portable), optical: first(Kind::Optical) }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// The media of a macOS host, from the output of `mount`: a disc file system (`cd9660`, `udf`,
/// `cddafs`) is optical; a FAT or exFAT volume of a `/dev/disk` under `/Volumes` is portable.
/// Hypothesis: macOS mounts no internal volume as FAT or exFAT; a USB stick or SD card nearly always is.
pub fn mac_media(mount_output: &str) -> Media {
    let mut media = Media::default();
    for line in mount_output.lines() {
        let Some((source, rest)) = line.split_once(" on ") else { continue };
        let Some((target, options)) = rest.rsplit_once(" (") else { continue };
        let fs = options.split([',', ')']).next().unwrap_or("").trim();
        let slot = match fs {
            "cd9660" | "udf" | "cddafs" => &mut media.optical,
            "msdos" | "exfat" if source.starts_with("/dev/disk") && target.starts_with("/Volumes/") => {
                &mut media.portable
            }
            _ => continue,
        };
        slot.get_or_insert_with(|| PathBuf::from(target));
    }
    media
}

/// Looks for media on this host. Windows has real drive letters, so it finds none.
pub fn detect_media() -> Media {
    #[cfg(target_os = "linux")]
    {
        let devices: Vec<BlockDevice> = std::fs::read_dir("/sys/block")
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| {
                        let dir = e.path();
                        let read =
                            |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default().trim().to_string();
                        let name = e.file_name().to_string_lossy().into_owned();
                        BlockDevice {
                            removable: read("removable") == "1",
                            usb: std::fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb")),
                            sd_card: name.starts_with("mmcblk") && read("device/type") == "SD",
                            sectors: read("size").parse().unwrap_or(0),
                            name,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        linux_media(&devices, &std::fs::read_to_string("/proc/mounts").unwrap_or_default())
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/sbin/mount").output().map(|o| o.stdout).unwrap_or_default();
        mac_media(&String::from_utf8_lossy(&out))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Media::default()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn drives_map_both_ways() {
        let map = DriveMap::new(None, &Media::default(), Some("C=/home/me/c"));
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
        let map = DriveMap::new(None, &Media::default(), None);
        let win = format!("{}\\mixedcase\\file.txt", map.to_windows(&base));
        // A case-insensitive filesystem (macOS) accepts the given spelling as it is; either way the
        // resolved path must reach the file.
        use std::os::unix::fs::MetadataExt;
        let resolved = map.resolve(&win).unwrap();
        let expected = base.join("MixedCase").join("File.TXT");
        assert_eq!(std::fs::metadata(resolved).unwrap().ino(), std::fs::metadata(expected).unwrap().ino());
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn dev(name: &str, removable: bool, usb: bool, sectors: u64) -> BlockDevice {
        BlockDevice { name: name.into(), removable, usb, sd_card: false, sectors }
    }

    #[test]
    fn home_is_c_and_media_take_a_b_d() {
        let media = Media {
            floppy: Some("/media/fd".into()),
            portable: Some("/run/media/me/STICK".into()),
            optical: Some("/run/media/me/DISC".into()),
        };
        let map = DriveMap::new(Some(Path::new("/home/me")), &media, None);
        assert_eq!(map.to_host("C:\\docs"), Some(PathBuf::from("/home/me/docs")));
        assert_eq!(map.to_windows(Path::new("/home/me/docs")), "C:\\docs");
        assert_eq!(map.to_windows(Path::new("/home")), "Z:\\home");
        assert_eq!(map.to_host("A:\\x"), Some(PathBuf::from("/media/fd/x")));
        assert_eq!(map.to_host("B:\\"), Some(PathBuf::from("/run/media/me/STICK")));
        assert_eq!(map.to_host("D:\\setup.exe"), Some(PathBuf::from("/run/media/me/DISC/setup.exe")));
        let none = DriveMap::new(Some(Path::new("/home/me")), &Media::default(), Some("D=/mnt/data"));
        assert_eq!(none.to_host("A:\\x"), None);
        assert_eq!(none.to_host("D:\\x"), Some(PathBuf::from("/mnt/data/x")));
    }

    #[test]
    fn linux_media_take_the_first_mounted_device_of_each_kind() {
        let devices = [
            dev("nvme0n1", false, false, 1 << 30),
            dev("sdc", true, true, 1 << 24),
            dev("sdb", false, true, 1 << 26), // a USB disk need not say removable
            dev("sdd", true, true, 2880),     // a USB floppy drive
            dev("sr0", true, false, 0),
            dev("loop0", false, false, 100),
            BlockDevice { name: "mmcblk0".into(), sd_card: true, ..Default::default() },
        ];
        let mounts = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
                      /dev/sdc1 /run/media/me/SECOND vfat rw 0 0\n\
                      /dev/sdb1 /run/media/me/MY\\040STICK exfat rw 0 0\n\
                      /dev/sdd /media/floppy vfat rw 0 0\n\
                      /dev/sr0 /run/media/me/DISC iso9660 ro 0 0\n";
        let media = linux_media(&devices, mounts);
        assert_eq!(media.portable, Some(PathBuf::from("/run/media/me/MY STICK")));
        assert_eq!(media.floppy, Some(PathBuf::from("/media/floppy")));
        assert_eq!(media.optical, Some(PathBuf::from("/run/media/me/DISC")));
        // Nothing mounted: no drive. An eMMC or NVMe partition is never portable.
        assert_eq!(linux_media(&devices, "/dev/nvme0n1p2 / ext4 rw 0 0\n"), Media::default());
        assert_eq!(
            linux_media(&devices[6..], "/dev/mmcblk0p1 /mnt/sd vfat rw 0 0\n").portable,
            Some(PathBuf::from("/mnt/sd"))
        );
        assert!(!dev("sd", true, true, 1 << 20).holds("/dev/sda1"));
    }

    #[test]
    fn mac_media_come_from_file_system_types() {
        let out = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
                   /dev/disk4s1 on /Volumes/NO NAME (msdos, local, nodev, nosuid, noowners)\n\
                   /dev/disk5 on /Volumes/Install (cd9660, local, nodev, nosuid, read-only, noowners)\n\
                   //me@server/share on /Volumes/share (smbfs, nodev, nosuid, mounted by me)\n";
        let media = mac_media(out);
        assert_eq!(media.portable, Some(PathBuf::from("/Volumes/NO NAME")));
        assert_eq!(media.optical, Some(PathBuf::from("/Volumes/Install")));
        assert_eq!(media.floppy, None);
    }
}
