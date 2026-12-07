//! The operating system `VER` reports: the distribution and kernel release on Linux, the product
//! and Darwin release on macOS, `uname` elsewhere on Unix, and the real `ver` of Windows.

use std::process::Command;
use std::sync::OnceLock;

use cmd_core::host::OsVersion;

/// This host's operating system, looked up once.
pub fn current() -> OsVersion {
    static CURRENT: OnceLock<OsVersion> = OnceLock::new();
    CURRENT.get_or_init(detect).clone()
}

/// `PRETTY_NAME` of an os-release file, else `NAME VERSION`, else `NAME`.
pub fn os_release_name(text: &str) -> Option<String> {
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('=').map(unquote))
            .filter(|v| !v.is_empty())
    };
    field("PRETTY_NAME").or_else(|| {
        let name = field("NAME")?;
        Some(match field("VERSION") {
            Some(version) => format!("{name} {version}"),
            None => name,
        })
    })
}

/// os-release values are shell words: optionally quoted, with `\` escaping `"`, `\`, `$` and `` ` ``.
fn unquote(value: &str) -> String {
    let v = value.trim();
    let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'');
    let inner = match quote {
        Some(q) if v.len() >= 2 && v.ends_with(q) => &v[1..v.len() - 1],
        _ => v,
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', Some('"') | None) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

/// `Microsoft Windows [Version 10.0.26100.2605]` → name and version.
pub fn parse_ver(text: &str) -> Option<OsVersion> {
    text.lines().find_map(|line| {
        let (name, rest) = line.trim().split_once(" [Version ")?;
        Some(OsVersion { name: name.to_string(), version: rest.strip_suffix(']')?.to_string() })
    })
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn detect() -> OsVersion {
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let real = format!("{root}\\System32\\cmd.exe");
        return run(&real, &["/d", "/c", "ver"])
            .and_then(|t| parse_ver(&t))
            .unwrap_or_else(|| OsVersion { name: "Microsoft Windows".into(), version: "10.0".into() });
    }
    let kernel = || run("uname", &["-r"]).unwrap_or_default();
    if cfg!(target_os = "linux") {
        let release = std::fs::read_to_string("/etc/os-release")
            .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
            .unwrap_or_default();
        let version = std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_string());
        return OsVersion {
            name: os_release_name(&release).unwrap_or_else(|| "Linux".into()),
            version: version.unwrap_or_else(|_| kernel()),
        };
    }
    if cfg!(target_os = "macos") {
        let product = run("sw_vers", &["-productName"]).unwrap_or_else(|| "macOS".into());
        let name = match run("sw_vers", &["-productVersion"]) {
            Some(v) => format!("{product} {v}"),
            None => product,
        };
        return OsVersion { name, version: kernel() };
    }
    OsVersion { name: run("uname", &["-s"]).unwrap_or_else(|| "Unix".into()), version: kernel() }
}

/// What `%OS%` holds on a Unix host: the system's own name, as `uname -s` spells it.
pub fn os_variable() -> String {
    match std::env::consts::OS {
        "linux" | "android" => "Linux".into(),
        "macos" => "Darwin".into(),
        "freebsd" => "FreeBSD".into(),
        "netbsd" => "NetBSD".into(),
        "openbsd" => "OpenBSD".into(),
        "dragonfly" => "DragonFly".into(),
        "solaris" | "illumos" => "SunOS".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_names_the_distribution() {
        assert_eq!(
            os_release_name("NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n").as_deref(),
            Some("Arch Linux")
        );
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION=\"24.04.1 LTS (Noble Numbat)\"\n";
        assert_eq!(os_release_name(ubuntu).as_deref(), Some("Ubuntu 24.04.1 LTS"));
        assert_eq!(os_release_name("NAME=Alpine\nVERSION='3.20'\n").as_deref(), Some("Alpine 3.20"));
        assert_eq!(
            os_release_name("PRETTY_NAME=\"A \\\"quoted\\\" \\$name\"\n").as_deref(),
            Some("A \"quoted\" $name")
        );
        assert_eq!(os_release_name("ID=none\n"), None);
    }

    #[test]
    fn windows_ver_splits_into_name_and_version() {
        let v = parse_ver("\r\nMicrosoft Windows [Version 10.0.26100.2605]\r\n").unwrap();
        assert_eq!((v.name.as_str(), v.version.as_str()), ("Microsoft Windows", "10.0.26100.2605"));
        assert_eq!(parse_ver("garbage"), None);
    }
}
