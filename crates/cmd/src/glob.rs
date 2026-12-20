//! Wildcard expansion for native programs on Unix (spec §8, "Wildcards for native programs"): a
//! Windows program expands `*` and `?` itself, a Unix program expects its caller to.

use std::path::{Path, PathBuf};

use cmd_core::winpath;

/// The names an argument stands for, or `None` when it is passed on as it is: quoted, without a
/// wildcard in its last component, with one in a directory part, or matching nothing.
///
/// `cwd_win`/`cwd_host` are the current directory in both forms; `resolve` turns a Windows path
/// into a host path, finding each component case-insensitively.
pub fn expand(
    arg: &str,
    quoted: bool,
    cwd_win: &str,
    cwd_host: &Path,
    resolve: impl Fn(&str) -> Option<PathBuf>,
) -> Option<Vec<String>> {
    if quoted {
        return None;
    }
    let cut = arg.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let (dir, pattern) = arg.split_at(cut);
    if pattern.is_empty() || !winpath::has_wildcard(pattern) || winpath::has_wildcard(dir) {
        return None;
    }
    let drive_path = winpath::split_drive(dir).0.is_some();
    let (host_dir, prefix) = if dir.is_empty() {
        (cwd_host.to_path_buf(), String::new())
    } else if dir.starts_with('/') && !drive_path {
        // A Unix path keeps its spelling.
        (PathBuf::from(dir), dir.to_string())
    } else if drive_path {
        let p = resolve(dir)?;
        let shown = format!("{}/", p.to_string_lossy().trim_end_matches('/'));
        (p, shown)
    } else {
        let p = resolve(&winpath::join(cwd_win, dir))?;
        let shown = match p.strip_prefix(cwd_host) {
            Ok(rel) if !rel.as_os_str().is_empty() => format!("{}/", rel.to_string_lossy()),
            _ => dir.replace('\\', "/"),
        };
        (p, shown)
    };
    let dot = pattern.starts_with('.');
    let mut names: Vec<String> = std::fs::read_dir(&host_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| (dot || !n.starts_with('.')) && winpath::wildcard_match(pattern, n))
        .collect();
    if names.is_empty() {
        return None;
    }
    names.sort_by_key(|n| n.to_lowercase());
    Some(names.into_iter().map(|n| format!("{prefix}{n}")).collect())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A folder holding `a.md`, `B.MD`, `c.txt`, `.hidden.md` and `sub/d.md`, mapped as `E:\`.
    fn folder(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("glob-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["a.md", "B.MD", "c.txt", ".hidden.md", "sub/d.md"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        dir.canonicalize().unwrap()
    }

    /// `E:\` is `dir`; components are found case-insensitively, as the drive map does.
    fn resolver(dir: &Path) -> impl Fn(&str) -> Option<PathBuf> + '_ {
        move |win: &str| {
            let rest = win.strip_prefix("E:")?;
            let mut p = dir.to_path_buf();
            for part in rest.split(['\\', '/']).filter(|s| !s.is_empty()) {
                let found = std::fs::read_dir(&p)
                    .ok()?
                    .filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .find(|n| n.eq_ignore_ascii_case(part))
                    .unwrap_or_else(|| part.to_string());
                p.push(found);
            }
            Some(p)
        }
    }

    fn run(dir: &Path, arg: &str, quoted: bool) -> Option<Vec<String>> {
        expand(arg, quoted, "E:\\", dir, resolver(dir))
    }

    #[test]
    fn an_unquoted_pattern_expands_sorted_case_insensitively() {
        let dir = folder("sorted");
        assert_eq!(run(&dir, "*.md", false).unwrap(), ["a.md", "B.MD"]);
    }

    #[test]
    fn a_quoted_pattern_or_one_without_a_match_stays_literal() {
        let dir = folder("literal");
        assert_eq!(run(&dir, "*.md", true), None);
        assert_eq!(run(&dir, "*.xyz", false), None);
        assert_eq!(run(&dir, "plain.md", false), None);
    }

    #[test]
    fn dot_files_need_a_dot_pattern() {
        let dir = folder("dots");
        assert_eq!(run(&dir, ".*.md", false).unwrap(), [".hidden.md"]);
        assert!(!run(&dir, "*", false).unwrap().iter().any(|n| n.starts_with('.')));
    }

    #[test]
    fn a_backslash_directory_is_found_case_insensitively_and_spelled_as_on_disk() {
        let dir = folder("subdir");
        assert_eq!(run(&dir, "SUB\\*.MD", false).unwrap(), ["sub/d.md"]);
        assert_eq!(run(&dir, "S*\\d.md", false), None);
    }

    #[test]
    fn a_drive_path_becomes_host_paths_and_a_unix_path_keeps_its_spelling() {
        let dir = folder("absolute");
        let host = dir.to_string_lossy().into_owned();
        assert_eq!(run(&dir, "E:\\*.txt", false).unwrap(), [format!("{host}/c.txt")]);
        assert_eq!(run(&dir, &format!("{host}/sub/*.md"), false).unwrap(), [format!("{host}/sub/d.md")]);
    }
}
