//! The running processes, for `TASKLIST` and `TASKKILL`: `/proc` on Linux, `ps` on macOS and the
//! BSDs. Windows has its own `tasklist.exe` and `taskkill.exe`, which win over the applets there.

use std::collections::HashMap;

use cmd_core::host::{ProcessInfo, SessionKind};

pub fn list() -> Vec<ProcessInfo> {
    #[cfg(target_os = "linux")]
    {
        from_proc()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        from_ps()
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// What `/proc/<pid>/stat` says (proc_pid_stat(5)).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // only Linux has /proc; the tests run anywhere
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stat {
    name: String,
    state: char,
    parent: u32,
    session: u32,
    /// The controlling terminal's device number; 0 for none.
    terminal: i64,
    /// User and system time, in clock ticks.
    ticks: u64,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_stat(text: &str) -> Option<Stat> {
    // The name is in parentheses and may hold blanks and parentheses itself.
    let (name, rest) = (text.find('(')?, text.rfind(')')?);
    let fields: Vec<&str> = text.get(rest + 1..)?.split_whitespace().collect();
    let number = |i: usize| -> Option<i64> { fields.get(i)?.parse().ok() };
    Some(Stat {
        name: text.get(name + 1..rest)?.to_string(),
        state: fields.first()?.chars().next()?,
        parent: number(1)? as u32,
        session: number(3)? as u32,
        terminal: number(4)?,
        ticks: (number(11)? + number(12)?) as u64,
    })
}

/// The Windows session a process would be in. Hypothesis (spec §8): Windows has no counterpart to a
/// Unix session, so a process without a controlling terminal counts as a service, one on a terminal
/// below `sshd` as a remote login, and any other as a login at the console.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn session_of(pid: u32, all: &HashMap<u32, Stat>) -> (SessionKind, u32) {
    let Some(stat) = all.get(&pid) else { return (SessionKind::Services, 0) };
    if stat.terminal == 0 {
        return (SessionKind::Services, 0);
    }
    let mut at = stat;
    // A parent that is gone ends the walk; so does a table read while it changed.
    for _ in 0..all.len() {
        let Some(parent) = all.get(&at.parent) else { break };
        if parent.name.starts_with("sshd") {
            return (SessionKind::Remote, stat.session);
        }
        at = parent;
    }
    (SessionKind::Console, stat.session)
}

#[cfg(target_os = "linux")]
fn from_proc() -> Vec<ProcessInfo> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    let stats: HashMap<u32, Stat> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            Some((pid, parse_stat(&std::fs::read_to_string(e.path().join("stat")).ok()?)?))
        })
        .collect();
    // SAFETY: `sysconf` has no preconditions.
    let per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).unwrap_or(100).max(1);
    let mut users: HashMap<u32, Option<String>> = HashMap::new();
    stats
        .iter()
        .map(|(&pid, stat)| {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let field = |key: &str, nth: usize| -> Option<u64> {
                let line = status.lines().find_map(|l| l.strip_prefix(key))?;
                line.split_whitespace().nth(nth)?.parse().ok()
            };
            let (session_kind, session) = session_of(pid, &stats);
            ProcessInfo {
                name: stat.name.clone(),
                pid,
                memory_kib: field("VmRSS:", 0).unwrap_or(0),
                parent: stat.parent,
                session_kind,
                session,
                // Running, sleeping, waiting for the disk, idle kernel thread.
                running: matches!(stat.state, 'R' | 'S' | 'D' | 'I'),
                // The second number is the effective user.
                user: field("Uid:", 1).and_then(|uid| {
                    let uid = u32::try_from(uid).ok()?;
                    users.entry(uid).or_insert_with(|| crate::identity::user_name(uid)).clone()
                }),
                cpu_seconds: stat.ticks / per_second,
            }
        })
        .collect()
}

/// The file names of the shared objects in a `/proc/<pid>/maps` text, each once, in map order.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn modules_in(maps: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in maps.lines() {
        let Some(path) = line.find('/').map(|i| &line[i..]) else { continue };
        let name = path.trim_end_matches(" (deleted)").rsplit('/').next().unwrap_or("");
        // `libc.so.6` is one, `ld.so.cache` is data.
        let versioned = name.split_once(".so.").is_some_and(|(_, v)| v.starts_with(|c: char| c.is_ascii_digit()));
        if (name.ends_with(".so") || versioned) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// The shared objects a process has loaded; none when the host does not show them to this user.
pub fn modules(pid: u32) -> Vec<String> {
    modules_in(&std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap_or_default())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn from_ps() -> Vec<ProcessInfo> {
    let Ok(out) =
        std::process::Command::new("ps").args(["-axo", "pid=,ppid=,rss=,stat=,tty=,sess=,user=,time=,comm="]).output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let parent = parts.next()?.parse().ok()?;
            let memory_kib = parts.next()?.parse().ok()?;
            let state = parts.next()?;
            let terminal = parts.next()?;
            let session = parts.next()?;
            let user = parts.next()?.to_string();
            let cpu_seconds = cpu_seconds(parts.next()?);
            let command = parts.collect::<Vec<_>>().join(" ");
            let name = command.rsplit('/').next()?.to_string();
            // macOS shows no usable session number (`sess` is 0), so a terminal's session is 1.
            let on_terminal = !terminal.starts_with('?') && terminal != "-";
            let session_kind = if on_terminal { SessionKind::Console } else { SessionKind::Services };
            let session = if on_terminal { session.parse().ok().filter(|n| *n > 0).unwrap_or(1) } else { 0 };
            Some(ProcessInfo {
                name,
                pid,
                memory_kib,
                parent,
                session_kind,
                session,
                running: state.starts_with(['R', 'S', 'I', 'U', 'D']),
                user: Some(user),
                cpu_seconds,
            })
        })
        .collect()
}

/// `ps`'s processor time, `[[dd-]hh:]mm:ss[.cc]`, in seconds.
#[cfg_attr(any(not(unix), target_os = "linux"), allow(dead_code))] // only `ps` hosts need it; the tests run anywhere
fn cpu_seconds(text: &str) -> u64 {
    let (days, clock) = text.split_once('-').unwrap_or(("0", text));
    let whole = clock.split('.').next().unwrap_or("");
    let seconds = whole.split(':').fold(0, |sum, part| sum * 60 + part.parse::<u64>().unwrap_or(0));
    days.parse::<u64>().unwrap_or(0) * 86_400 + seconds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(u32, &str, u32, u32, i64)]) -> HashMap<u32, Stat> {
        rows.iter()
            .map(|&(pid, name, parent, session, terminal)| {
                (pid, Stat { name: name.into(), state: 'S', parent, session, terminal, ticks: 0 })
            })
            .collect()
    }

    #[test]
    fn a_stat_line_is_read_past_an_odd_name() {
        let line = "4711 (a) b (c) S 12 4711 4700 34816 4711 4194304 95 0 0 0 150 50 0 0 20 0 1 0 3195927 6467584 535";
        let stat = parse_stat(line).unwrap();
        assert_eq!((stat.name.as_str(), stat.state), ("a) b (c", 'S'));
        assert_eq!((stat.parent, stat.session, stat.terminal, stat.ticks), (12, 4700, 34816, 200));
        assert_eq!(parse_stat("nonsense"), None);
    }

    #[test]
    fn sessions_are_services_console_or_remote() {
        let all = table(&[
            (1, "systemd", 0, 1, 0),
            (10, "sshd", 1, 10, 0),
            (11, "sshd-session", 10, 11, 0),
            (12, "bash", 11, 12, 34816),
            (13, "vim", 12, 12, 34816),
            (20, "login", 1, 20, 1025),
            (21, "bash", 20, 20, 1025),
        ]);
        assert_eq!(session_of(10, &all), (SessionKind::Services, 0));
        assert_eq!(session_of(13, &all), (SessionKind::Remote, 12));
        assert_eq!(session_of(21, &all), (SessionKind::Console, 20));
        assert_eq!(session_of(99, &all), (SessionKind::Services, 0));
    }

    #[test]
    fn modules_are_the_shared_objects_of_the_maps() {
        let maps = "55d0-55d1 r--p 00000000 00:1b 42   /usr/bin/bash\n\
                    7f00-7f01 r--p 00000000 00:1b 43   /usr/lib/libc.so.6\n\
                    7f01-7f02 r-xp 00001000 00:1b 43   /usr/lib/libc.so.6\n\
                    7f03-7f04 r--p 00000000 00:1b 44   /usr/lib/ld.so (deleted)\n\
                    7f05-7f06 r--p 00000000 00:1b 45   /etc/ld.so.cache\n\
                    7ffc-7ffd rw-p 00000000 00:00 0    [stack]\n";
        assert_eq!(modules_in(maps), ["libc.so.6", "ld.so"]);
    }

    #[test]
    fn processor_time_of_ps_in_seconds() {
        assert_eq!(cpu_seconds("0:01.52"), 1);
        assert_eq!(cpu_seconds("12:34:56"), 45_296);
        assert_eq!(cpu_seconds("2-00:00:01"), 172_801);
    }
}
