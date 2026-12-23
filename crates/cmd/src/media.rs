//! Finds the floppies, portable disks and optical discs of the host, and mounts them on demand.
//! Linux reads `/sys/block` and `/proc/mounts` and mounts through udisks; macOS reads `mount`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A medium the host found: the device node of the partition (or disk) that holds its file system,
/// and where it is mounted, if anywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Medium {
    pub device: PathBuf,
    pub mount: Option<PathBuf>,
}

impl Medium {
    pub fn mounted(device: &str, mount: &str) -> Self {
        Self { device: device.into(), mount: Some(mount.into()) }
    }
    pub fn unmounted(device: &str) -> Self {
        Self { device: device.into(), mount: None }
    }
}

/// The first medium of each kind the host has; a mounted one wins over an unmounted one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    /// `A:` - a floppy disk.
    pub floppy: Option<Medium>,
    /// `B:` - a portable disk: USB stick or disk, SD card, anything the kernel calls removable.
    pub portable: Option<Medium>,
    /// `D:` - an optical disc.
    pub optical: Option<Medium>,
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
    /// Its partitions (`sdb1`, `mmcblk0p1`), in order.
    pub partitions: Vec<String>,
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

    /// The node an unmounted medium would be mounted from: its first partition, else the disk.
    fn node(&self) -> String {
        format!("/dev/{}", self.partitions.first().unwrap_or(&self.name))
    }
}

/// One line of `/proc/mounts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub source: String,
    pub target: PathBuf,
    pub fs_type: String,
}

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

/// The entries of a `/proc/mounts` text.
pub fn parse_mounts(text: &str) -> Vec<MountEntry> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (source, target, fs_type) = (fields.next()?, fields.next()?, fields.next()?);
            Some(MountEntry {
                source: unescape_mount(source),
                target: unescape_mount(target).into(),
                fs_type: fs_type.into(),
            })
        })
        .collect()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// The media of a Linux host: of each kind, the first device (by name) with a mounted partition, at
/// the first mount point listed for it; failing that, the first device of the kind, unmounted.
pub fn linux_media(devices: &[BlockDevice], mounts: &str) -> Media {
    let mounts = parse_mounts(mounts);
    let mut sorted: Vec<&BlockDevice> = devices.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let first = |kind: Kind| {
        let of_kind = || sorted.iter().filter(|d| d.kind() == Some(kind));
        of_kind()
            .find_map(|d| {
                let m = mounts.iter().find(|m| d.holds(&m.source))?;
                Some(Medium { device: m.source.clone().into(), mount: Some(m.target.clone()) })
            })
            .or_else(|| of_kind().next().map(|d| Medium::unmounted(&d.node())))
    };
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
        slot.get_or_insert_with(|| Medium::mounted(source, target));
    }
    media
}

/// `udisksctl mount` says `Mounted /dev/sdb1 at /run/media/me/STICK` (older versions add a full stop).
pub fn parse_udisks_mounted(text: &str) -> Option<PathBuf> {
    let at =
        text.lines().find_map(|l| l.trim().strip_prefix("Mounted ")?.split_once(" at ").map(|(_, at)| at.trim()))?;
    Some(PathBuf::from(at.strip_suffix('.').unwrap_or(at)))
}

/// `udisksctl loop-setup` says `Mapped file disk.img as /dev/loop0.`
pub fn parse_udisks_mapped(text: &str) -> Option<PathBuf> {
    let dev =
        text.lines().find_map(|l| l.trim().strip_prefix("Mapped file ")?.rsplit_once(" as ").map(|(_, d)| d.trim()))?;
    Some(PathBuf::from(dev.strip_suffix('.').unwrap_or(dev)))
}

/// How the drive map finds, mounts and lets go of media. The real one asks the system; tests use
/// [`Nothing`].
pub trait Mounter {
    /// The media present now.
    fn media(&self) -> Media;
    /// Where a device is mounted already, if anywhere.
    fn mount_point(&self, device: &Path) -> Option<PathBuf>;
    /// Mounts a device; where it ended up.
    fn mount(&self, device: &Path) -> Option<PathBuf>;
    /// Attaches a disk image as a loop device; the device.
    fn attach(&self, image: &Path) -> Option<PathBuf>;
    /// Unmounts a device.
    fn unmount(&self, device: &Path) -> bool;
    /// Unmounts an attached image and detaches its loop device.
    fn detach(&self, device: &Path) -> bool {
        self.unmount(device)
    }
    /// Whether a device is still there.
    fn present(&self, device: &Path) -> bool {
        device.exists()
    }
    /// The device of the EFI system partition.
    fn system_partition(&self) -> Option<PathBuf> {
        None
    }
}

/// A host without removable media.
pub struct Nothing;

impl Mounter for Nothing {
    fn media(&self) -> Media {
        Media::default()
    }
    fn mount_point(&self, _device: &Path) -> Option<PathBuf> {
        None
    }
    fn mount(&self, _device: &Path) -> Option<PathBuf> {
        None
    }
    fn attach(&self, _image: &Path) -> Option<PathBuf> {
        None
    }
    fn unmount(&self, _device: &Path) -> bool {
        false
    }
}

/// The system: sysfs and `/proc/mounts` to look, udisks to mount without asking for a password.
pub struct System;

fn udisksctl(args: &[&str]) -> Option<String> {
    let out = Command::new("udisksctl").args(args).arg("--no-user-interaction").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The mounts of this host (Linux); empty elsewhere.
pub fn mounts() -> Vec<MountEntry> {
    parse_mounts(&std::fs::read_to_string("/proc/mounts").unwrap_or_default())
}

impl Mounter for System {
    fn media(&self) -> Media {
        detect_media()
    }
    fn mount_point(&self, device: &Path) -> Option<PathBuf> {
        let device = std::fs::canonicalize(device).unwrap_or_else(|_| device.to_path_buf());
        mounts().into_iter().find(|m| Path::new(&m.source) == device).map(|m| m.target)
    }
    fn mount(&self, device: &Path) -> Option<PathBuf> {
        let text = udisksctl(&["mount", "-b", &device.to_string_lossy()])?;
        parse_udisks_mounted(&text).or_else(|| self.mount_point(device))
    }
    fn attach(&self, image: &Path) -> Option<PathBuf> {
        parse_udisks_mapped(&udisksctl(&["loop-setup", "-f", &image.to_string_lossy()])?)
    }
    fn unmount(&self, device: &Path) -> bool {
        udisksctl(&["unmount", "-b", &device.to_string_lossy()]).is_some()
    }
    fn detach(&self, device: &Path) -> bool {
        let _ = self.unmount(device);
        udisksctl(&["loop-delete", "-b", &device.to_string_lossy()]).is_some()
    }
    fn system_partition(&self) -> Option<PathBuf> {
        let out = Command::new("lsblk").args(["-nrpo", "NAME,PARTTYPE"]).output().ok()?;
        parse_system_partition(&String::from_utf8_lossy(&out.stdout))
    }
}

/// The partition type GUID of an EFI system partition (UEFI Specification, *GPT Partition Entry*).
const EFI_SYSTEM_PARTITION: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

/// The first EFI system partition in `lsblk -nrpo NAME,PARTTYPE`.
fn parse_system_partition(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let (device, kind) = line.split_once(' ')?;
        kind.trim().eq_ignore_ascii_case(EFI_SYSTEM_PARTITION).then(|| device.into())
    })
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
                        let mut partitions: Vec<String> = std::fs::read_dir(&dir)
                            .map(|d| {
                                d.filter_map(Result::ok)
                                    .map(|p| p.file_name().to_string_lossy().into_owned())
                                    .filter(|p| p.starts_with(&name) && dir.join(p).join("partition").exists())
                                    .collect()
                            })
                            .unwrap_or_default();
                        partitions.sort();
                        BlockDevice {
                            removable: read("removable") == "1",
                            usb: std::fs::canonicalize(&dir).is_ok_and(|p| p.to_string_lossy().contains("/usb")),
                            sd_card: name.starts_with("mmcblk") && read("device/type") == "SD",
                            sectors: read("size").parse().unwrap_or(0),
                            partitions,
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
        let out = Command::new("/sbin/mount").output().map(|o| o.stdout).unwrap_or_default();
        mac_media(&String::from_utf8_lossy(&out))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Media::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, removable: bool, usb: bool, sectors: u64) -> BlockDevice {
        BlockDevice { name: name.into(), removable, usb, sectors, ..Default::default() }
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
            BlockDevice {
                name: "mmcblk0".into(),
                sd_card: true,
                partitions: vec!["mmcblk0p1".into()],
                ..Default::default()
            },
        ];
        let mounts = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
                      /dev/sdc1 /run/media/me/SECOND vfat rw 0 0\n\
                      /dev/sdb1 /run/media/me/MY\\040STICK exfat rw 0 0\n\
                      /dev/sdd /media/floppy vfat rw 0 0\n\
                      /dev/sr0 /run/media/me/DISC iso9660 ro 0 0\n";
        let media = linux_media(&devices, mounts);
        assert_eq!(media.portable, Some(Medium::mounted("/dev/sdb1", "/run/media/me/MY STICK")));
        assert_eq!(media.floppy, Some(Medium::mounted("/dev/sdd", "/media/floppy")));
        assert_eq!(media.optical, Some(Medium::mounted("/dev/sr0", "/run/media/me/DISC")));
        assert!(!dev("sd", true, true, 1 << 20).holds("/dev/sda1"));
    }

    // Given media that nobody mounted - an empty disc drive, a freshly inserted SD card - the
    // first of each kind is still found, so its drive can say "not ready" or get mounted.
    #[test]
    fn unmounted_media_are_found_by_their_first_partition() {
        let devices = [
            dev("sr0", true, false, 0),
            BlockDevice {
                name: "mmcblk0".into(),
                sd_card: true,
                partitions: vec!["mmcblk0p1".into()],
                ..Default::default()
            },
            dev("nvme0n1", false, false, 1 << 30),
        ];
        let media = linux_media(&devices, "/dev/nvme0n1p2 / ext4 rw 0 0\n");
        assert_eq!(media.portable, Some(Medium::unmounted("/dev/mmcblk0p1")));
        assert_eq!(media.optical, Some(Medium::unmounted("/dev/sr0")));
        assert_eq!(media.floppy, None);
    }

    #[test]
    fn mac_media_come_from_file_system_types() {
        let out = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
                   /dev/disk4s1 on /Volumes/NO NAME (msdos, local, nodev, nosuid, noowners)\n\
                   /dev/disk5 on /Volumes/Install (cd9660, local, nodev, nosuid, read-only, noowners)\n\
                   //me@server/share on /Volumes/share (smbfs, nodev, nosuid, mounted by me)\n";
        let media = mac_media(out);
        assert_eq!(media.portable, Some(Medium::mounted("/dev/disk4s1", "/Volumes/NO NAME")));
        assert_eq!(media.optical, Some(Medium::mounted("/dev/disk5", "/Volumes/Install")));
        assert_eq!(media.floppy, None);
    }

    #[test]
    fn the_efi_system_partition_is_known_by_its_type() {
        let text = "/dev/sda \n/dev/sda1 0fc63daf-8483-4772-8e79-3d69d8477de4\n\
                    /dev/sda2 C12A7328-F81F-11D2-BA4B-00A0C93EC93B\n/dev/sr0 \n";
        assert_eq!(parse_system_partition(text), Some("/dev/sda2".into()));
        assert_eq!(parse_system_partition("/dev/sda \n"), None);
    }

    #[test]
    fn udisks_answers_are_read() {
        assert_eq!(
            parse_udisks_mounted("Mounted /dev/sdb1 at /run/media/me/STICK\n"),
            Some("/run/media/me/STICK".into())
        );
        assert_eq!(parse_udisks_mounted("Mounted /dev/sdb1 at /media/x.\n"), Some("/media/x".into()));
        assert_eq!(parse_udisks_mapped("Mapped file /home/me/a.img as /dev/loop3.\n"), Some("/dev/loop3".into()));
        assert_eq!(parse_udisks_mounted("Error"), None);
    }
}
