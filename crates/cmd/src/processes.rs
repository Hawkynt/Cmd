//! The running processes, for `TASKLIST`: `/proc` on Linux, `ps` on macOS and the BSDs. Windows
//! has its own `tasklist.exe`, which wins over the applet there.

use cmd_core::host::ProcessInfo;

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

#[cfg(target_os = "linux")]
fn from_proc() -> Vec<ProcessInfo> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let name = std::fs::read_to_string(e.path().join("comm")).ok()?.trim_end().to_string();
            let status = std::fs::read_to_string(e.path().join("status")).unwrap_or_default();
            let memory_kib = status
                .lines()
                .find_map(|l| l.strip_prefix("VmRSS:"))
                .and_then(|v| v.split_whitespace().next()?.parse().ok())
                .unwrap_or(0);
            Some(ProcessInfo { name, pid, memory_kib })
        })
        .collect()
}

#[cfg(all(unix, not(target_os = "linux")))]
fn from_ps() -> Vec<ProcessInfo> {
    let Ok(out) = std::process::Command::new("ps").args(["-axo", "pid=,rss=,comm="]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let memory_kib = parts.next()?.parse().ok()?;
            let command = parts.collect::<Vec<_>>().join(" ");
            let name = command.rsplit('/').next()?.to_string();
            Some(ProcessInfo { name, pid, memory_kib })
        })
        .collect()
}
