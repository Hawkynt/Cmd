//! The `mkfs.*` tools `FORMAT` drives: which file systems this host can make, and the command line
//! for each. The switches were taken from each tool's `--help` and tried on a disk image.

use std::path::{Path, PathBuf};

/// Aliases of `mkfs.fat` and helpers that only look like file systems.
const SKIPPED: [&str; 2] = ["vfat", "msdos"];

/// The folders searched for `mkfs.*` besides `PATH`.
const SBIN: [&str; 4] = ["/usr/local/sbin", "/usr/sbin", "/sbin", "/usr/bin"];

/// The suffix of every `mkfs.<name>` in these folders, lower case, without aliases or FUSE helpers.
pub fn tools_in(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(fs) = name.strip_prefix("mkfs.") else { continue };
            let fs = fs.to_ascii_lowercase();
            if fs.is_empty() || fs.contains('.') || found.iter().any(|(f, _)| *f == fs) {
                continue;
            }
            found.push((fs, e.path()));
        }
    }
    found.sort();
    found
}

/// `PATH` and then the system folders, where the formatting tools live.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(SBIN.iter().map(PathBuf::from));
    dirs
}

/// The `mkfs.*` tools of this host.
pub fn tools() -> Vec<(String, PathBuf)> {
    tools_in(&search_dirs())
}

/// A program in `PATH` or the system folders.
pub fn find_program(name: &str) -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The file system names `FORMAT /FS:` accepts for these tools: `FAT` and `FAT32` for `mkfs.fat`
/// (or one of its aliases), every other tool by its upper-cased name.
pub fn names(tools: &[(String, PathBuf)]) -> Vec<String> {
    let mut out = Vec::new();
    if tools.iter().any(|(t, _)| t == "fat" || SKIPPED.contains(&t.as_str())) {
        out.extend(["FAT".to_string(), "FAT32".to_string()]);
    }
    out.extend(
        tools.iter().filter(|(t, _)| t != "fat" && !SKIPPED.contains(&t.as_str())).map(|(t, _)| t.to_ascii_uppercase()),
    );
    out
}

/// The tool that makes a file system of `FORMAT`'s name.
pub fn tool_for<'a>(tools: &'a [(String, PathBuf)], fs: &str) -> Option<&'a Path> {
    let wanted = match fs {
        "FAT" | "FAT32" => vec!["fat", "vfat", "msdos"],
        other => vec![other],
    };
    wanted.iter().find_map(|w| tools.iter().find(|(t, _)| t.eq_ignore_ascii_case(w)).map(|(_, p)| p.as_path()))
}

/// What one format asks of the tool.
pub struct Job<'a> {
    pub fs: &'a str,
    pub target: &'a Path,
    pub label: Option<&'a str>,
    pub serial: u32,
    /// Bytes per allocation unit.
    pub cluster: Option<u32>,
    /// An empty folder, for the tools that build a file system from one.
    pub source: &'a Path,
}

/// The arguments for the tool (without the tool itself): forced, quiet, with the label, serial and
/// allocation unit where the tool takes them.
pub fn arguments(job: &Job) -> Vec<String> {
    let target = job.target.to_string_lossy().into_owned();
    let source = job.source.to_string_lossy().into_owned();
    let mut a: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    let label = job.label.unwrap_or("");
    let has_label = job.label.is_some_and(|l| !l.is_empty());
    let cluster = job.cluster.map(|c| c.to_string());
    match job.fs {
        "FAT" | "FAT32" => {
            if job.fs == "FAT32" {
                push(&["-F", "32"]);
            }
            push(&["-i", &format!("{:08X}", job.serial)]);
            if has_label {
                push(&["-n", label]);
            }
            if let Some(c) = job.cluster {
                push(&["-s", &(c / 512).max(1).to_string()]);
            }
            push(&[&target]);
        }
        "EXFAT" => {
            push(&["-i", &format!("0x{:08X}", job.serial)]);
            if has_label {
                push(&["-L", label]);
            }
            if let Some(c) = &cluster {
                push(&["-c", c]);
            }
            push(&[&target]);
        }
        "NTFS" => {
            push(&["-Q", "-F"]);
            if has_label {
                push(&["-L", label]);
            }
            if let Some(c) = &cluster {
                push(&["-c", c]);
            }
            push(&[&target]);
        }
        "EXT2" | "EXT3" | "EXT4" => {
            push(&["-F", "-q"]);
            if has_label {
                push(&["-L", label]);
            }
            if let Some(c) = &cluster {
                push(&["-b", c]);
            }
            push(&[&target]);
        }
        "XFS" => {
            push(&["-f", "-q"]);
            if has_label {
                push(&["-L", &label.chars().take(12).collect::<String>()]);
            }
            if let Some(c) = &cluster {
                push(&["-b", &format!("size={c}")]);
            }
            push(&[&target]);
        }
        "BTRFS" | "NILFS2" | "BCACHEFS" => {
            push(&["-f"]);
            if job.fs != "BCACHEFS" {
                push(&["-q"]);
            }
            if has_label {
                push(&["-L", label]);
            }
            push(&[&target]);
        }
        "F2FS" => {
            push(&["-f", "-q"]);
            if has_label {
                push(&["-l", label]);
            }
            push(&[&target]);
        }
        "JFS" | "APFS" => {
            if job.fs == "JFS" {
                push(&["-q"]);
            }
            if has_label {
                push(&["-L", label]);
            }
            push(&[&target]);
        }
        "REISERFS" => {
            push(&["-f", "-f", "-q"]);
            if has_label {
                push(&["-l", label]);
            }
            push(&[&target]);
        }
        "OCFS2" => {
            push(&["-F", "-q", "-M", "local"]);
            if has_label {
                push(&["-L", label]);
            }
            push(&[&target]);
        }
        "GFS2" => {
            push(&["-O", "-p", "lock_nolock", "-j", "1"]);
            if has_label {
                push(&["-t", &format!("cmd:{label}")]);
            }
            push(&[&target]);
        }
        "BFS" => {
            if has_label {
                push(&["-V", &label.chars().take(6).collect::<String>()]);
            }
            push(&[&target]);
        }
        "UDF" => {
            if has_label {
                push(&[&format!("--label={label}")]);
            }
            push(&[&target]);
        }
        "HFSPLUS" | "HFS" => {
            if has_label {
                push(&["-v", label]);
            }
            push(&[&target]);
        }
        "CRAMFS" => {
            if has_label {
                push(&["-n", label]);
            }
            push(&[&source, &target]);
        }
        "EROFS" => {
            if has_label {
                push(&["-L", label]);
            }
            push(&[&target, &source]);
        }
        "JFFS2" => push(&["-r", &source, "-o", &target]),
        // A NAND flash of 2 KiB pages and 124 KiB erase blocks, the most common geometry.
        "UBIFS" => push(&["-r", &source, "-m", "2048", "-e", "126976", "-c", "4096", "-o", &target]),
        _ => push(&[&target]),
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_found_once_without_aliases_and_helpers() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/test-tmp/mkfs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for t in ["mkfs.fat", "mkfs.vfat", "mkfs.ext4", "mkfs.fuse.bcachefs", "mkfs.NTFS", "fsck.ext4"] {
            std::fs::write(dir.join(t), "").unwrap();
        }
        let tools = tools_in(&[dir.clone(), dir.clone()]);
        let found: Vec<&str> = tools.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(found, ["ext4", "fat", "ntfs", "vfat"]);
        assert_eq!(names(&tools), ["FAT", "FAT32", "EXT4", "NTFS"]);
        assert_eq!(tool_for(&tools, "FAT32"), Some(dir.join("mkfs.fat").as_path()));
        assert_eq!(tool_for(&tools, "XFS"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_tool_gets_its_own_switches() {
        let job = |fs, label| Job {
            fs,
            target: Path::new("/dev/sdx1"),
            label,
            serial: 0x1A2B_3C4D,
            cluster: Some(4096),
            source: Path::new("/empty"),
        };
        assert_eq!(
            arguments(&job("FAT32", Some("GAMES"))),
            ["-F", "32", "-i", "1A2B3C4D", "-n", "GAMES", "-s", "8", "/dev/sdx1"]
        );
        assert_eq!(arguments(&job("FAT", None)), ["-i", "1A2B3C4D", "-s", "8", "/dev/sdx1"]);
        assert_eq!(arguments(&job("EXFAT", Some("x"))), ["-i", "0x1A2B3C4D", "-L", "x", "-c", "4096", "/dev/sdx1"]);
        assert_eq!(arguments(&job("NTFS", Some("Data"))), ["-Q", "-F", "-L", "Data", "-c", "4096", "/dev/sdx1"]);
        assert_eq!(arguments(&job("EXT4", Some("root"))), ["-F", "-q", "-L", "root", "-b", "4096", "/dev/sdx1"]);
        assert_eq!(arguments(&job("BFS", Some("TESTLBL"))), ["-V", "TESTLB", "/dev/sdx1"]);
        assert_eq!(arguments(&job("CRAMFS", None)), ["/empty", "/dev/sdx1"]);
        assert_eq!(arguments(&job("EROFS", Some("ro"))), ["-L", "ro", "/dev/sdx1", "/empty"]);
        assert_eq!(arguments(&job("MINIX", Some("ignored"))), ["/dev/sdx1"]);
    }
}
