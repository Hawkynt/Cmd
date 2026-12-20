//! The Windows path model the interpreter speaks: `X:\dir\name.ext`. It is pure string logic; the
//! host maps these paths onto its own filesystem.

/// True for either path separator; cmd accepts `/` wherever a path is expected.
pub fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Splits a leading drive (`C:`) off a path.
pub fn split_drive(path: &str) -> (Option<char>, &str) {
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(d), Some(':')) if d.is_ascii_alphabetic() => (Some(d.to_ascii_uppercase()), &path[2..]),
        _ => (None, path),
    }
}

/// The drive letter of an absolute path, `C` for `C:\x`.
pub fn drive_of(path: &str) -> Option<char> {
    split_drive(path).0
}

/// Splits a UNC path `\\server\share\rest` into server, share and the rest (without its leading
/// separator). Device paths (`\\?\`, `\\.\`) are not UNC paths.
pub fn split_unc(path: &str) -> Option<(&str, &str, &str)> {
    let mut chars = path.chars();
    if !(chars.next().is_some_and(is_sep) && chars.next().is_some_and(is_sep)) {
        return None;
    }
    let body = &path[2..];
    let (server, after) = body.split_once(is_sep)?;
    let (share, rest) = after.split_once(is_sep).unwrap_or((after, ""));
    let valid = |s: &str| !s.is_empty() && s != "." && s != "?";
    (valid(server) && valid(share)).then_some((server, share, rest))
}

/// Resolves `path` against the current directory of its drive. `cwd_of` yields the current
/// directory (`X:\...`) of a drive; `current` is the current drive's directory.
pub fn absolutize(current: &str, cwd_of: impl Fn(char) -> String, path: &str) -> String {
    if split_unc(path).is_some() {
        return normalize(path);
    }
    let (drive, rest) = split_drive(path);
    let base = match drive {
        Some(d) if Some(d) == drive_of(current) => current.to_string(),
        Some(d) => cwd_of(d),
        None => current.to_string(),
    };
    let joined = if rest.starts_with(is_sep) {
        format!("{}:{}", drive_of(&base).unwrap_or('C'), rest)
    } else if rest.is_empty() {
        base
    } else {
        format!("{}\\{}", base.trim_end_matches(is_sep), rest)
    };
    normalize(&joined)
}

/// Normalizes an absolute path: one backslash between components, `.` and `..` resolved, the
/// drive letter upper-cased, and a trailing separator kept only for the root.
pub fn normalize(path: &str) -> String {
    if let Some((server, share, rest)) = split_unc(path) {
        // `..` stops at the share, as it stops at a drive's root.
        let rest = normalize(&format!("C:\\{rest}"));
        let rest = rest[3..].trim_start_matches('\\');
        let tail = if rest.is_empty() { String::new() } else { format!("\\{rest}") };
        return format!("\\\\{server}\\{share}{tail}");
    }
    let (drive, rest) = split_drive(path);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(is_sep) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let drive = drive.map(|d| format!("{d}:")).unwrap_or_default();
    format!("{drive}\\{}", parts.join("\\"))
}

/// The last component of a path.
pub fn file_name(path: &str) -> &str {
    let (_, rest) = split_drive(path);
    rest.rsplit(is_sep).next().unwrap_or("")
}

/// Everything before the last component, without a trailing separator (except the root).
pub fn parent(path: &str) -> String {
    let (drive, rest) = split_drive(path);
    let cut = rest.rfind(is_sep).unwrap_or(0);
    let mut dir = rest[..cut].to_string();
    if dir.is_empty() && rest.starts_with(is_sep) {
        dir.push('\\');
    }
    match drive {
        Some(d) => format!("{d}:{dir}"),
        None => dir,
    }
}

/// Splits a file name into stem and extension (with its dot); the extension starts at the last dot.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    }
}

/// Joins a directory and a relative name.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with(is_sep) || dir.is_empty() { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
}

/// True when `name` contains a `*` or `?` wildcard.
pub fn has_wildcard(name: &str) -> bool {
    name.contains(['*', '?'])
}

/// Matches a file name against a wildcard pattern case-insensitively. As in cmd, `*.*` matches
/// names without a dot and a trailing `.*` may match nothing.
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    if p == ['*', '.', '*'] {
        return true;
    }
    fn go(p: &[char], n: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&p[1..], &n[i..])),
            // `?` takes one character, or none where the name or its stem ends.
            Some('?') => {
                let at_end = n.is_empty() || n[0] == '.';
                (!at_end && go(&p[1..], &n[1..])) || (at_end && go(&p[1..], n))
            }
            Some('.') if n.is_empty() && p[1..].iter().all(|c| *c == '*') => true,
            Some(c) => n.first() == Some(c) && go(&p[1..], &n[1..]),
        }
    }
    go(&p, &n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn unc_paths_keep_their_server_and_share() {
        assert_eq!(super::split_unc(r"\\files\deploy\a\b"), Some(("files", "deploy", r"a\b")));
        assert_eq!(super::split_unc("//files/deploy"), Some(("files", "deploy", "")));
        assert_eq!(super::split_unc(r"\\?\C:\x"), None);
        assert_eq!(super::split_unc(r"\\files"), None);
        assert_eq!(super::normalize(r"\\files\deploy\a\..\..\b\"), r"\\files\deploy\b");
        assert_eq!(super::absolutize(r"C:\work", |_| String::new(), "//files/deploy/x"), r"\\files\deploy\x");
    }

    use super::*;

    fn cwd(d: char) -> String {
        format!("{d}:\\")
    }

    #[test]
    fn relative_paths_resolve_against_the_current_directory() {
        assert_eq!(absolutize("C:\\work", cwd, "sub\\..\\x.txt"), "C:\\work\\x.txt");
        assert_eq!(absolutize("C:\\work", cwd, "\\root"), "C:\\root");
        assert_eq!(absolutize("C:\\work", cwd, "d:data"), "D:\\data");
        assert_eq!(absolutize("C:\\work", cwd, "C:"), "C:\\work");
        assert_eq!(absolutize("C:\\work", cwd, "a/b"), "C:\\work\\a\\b");
    }

    #[test]
    fn normalize_never_climbs_above_the_root() {
        assert_eq!(normalize("C:\\..\\..\\x"), "C:\\x");
        assert_eq!(normalize("c:\\"), "C:\\");
    }

    #[test]
    fn components() {
        assert_eq!(file_name("C:\\a\\b.txt"), "b.txt");
        assert_eq!(parent("C:\\a\\b.txt"), "C:\\a");
        assert_eq!(parent("C:\\b.txt"), "C:\\");
        assert_eq!(split_ext("archive.tar.gz"), ("archive.tar", ".gz"));
        assert_eq!(split_ext("README"), ("README", ""));
    }

    #[test]
    fn wildcards_follow_cmd_rules() {
        assert!(wildcard_match("*.txt", "A.TXT"));
        assert!(wildcard_match("*.*", "Makefile"));
        assert!(wildcard_match("file.*", "file"));
        assert!(wildcard_match("?.c", "a.c"));
        assert!(!wildcard_match("*.txt", "a.txt.bak"));
        assert!(!wildcard_match("a?", "abc"));
    }
}
