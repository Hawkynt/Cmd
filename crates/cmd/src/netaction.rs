//! `IPCONFIG /FLUSHDNS /RELEASE /RENEW /DISPLAYDNS` on a Unix host (spec §8, "Network actions"):
//! each asks the tool of the service that owns the job — systemd-resolved or nscd for the resolver
//! cache, NetworkManager, systemd-networkd or dhclient for the leases. The plans are pure, so the
//! tests check which commands would run without touching the network.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use cmd_core::host::{CachedRecord, NetworkAction};

/// The tool that releases and renews leases: that of whoever manages the addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseTool {
    NetworkManager,
    Networkd,
    Dhclient,
}

/// The commands that release (`renew` false) or renew the leases of `adapters`.
pub fn lease_plan(tool: LeaseTool, renew: bool, adapters: &[String]) -> Vec<(String, Vec<String>)> {
    adapters
        .iter()
        .map(|a| match (tool, renew) {
            (LeaseTool::NetworkManager, false) => {
                ("nmcli".into(), vec!["device".into(), "disconnect".into(), a.clone()])
            }
            (LeaseTool::NetworkManager, true) => ("nmcli".into(), vec!["device".into(), "connect".into(), a.clone()]),
            (LeaseTool::Networkd, false) => ("networkctl".into(), vec!["down".into(), a.clone()]),
            (LeaseTool::Networkd, true) => ("networkctl".into(), vec!["reconfigure".into(), a.clone()]),
            (LeaseTool::Dhclient, false) => ("dhclient".into(), vec!["-r".into(), a.clone()]),
            (LeaseTool::Dhclient, true) => ("dhclient".into(), vec![a.clone()]),
        })
        .collect()
}

/// The adapters an `IPCONFIG /RELEASE [adapter]` means: those matching the name (case-insensitive,
/// `*` matches any run of characters), or all of them without a name.
pub fn matching_adapters(all: &[String], pattern: Option<&str>) -> Vec<String> {
    let Some(pattern) = pattern else { return all.to_vec() };
    all.iter().filter(|a| wildcard(&pattern.to_ascii_lowercase(), &a.to_ascii_lowercase())).cloned().collect()
}

fn wildcard(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            text.starts_with(head)
                && (0..=text.len() - head.len())
                    .any(|i| text.is_char_boundary(head.len() + i) && wildcard(tail, &text[head.len() + i..]))
        }
    }
}

/// Whether a tool's failure means it lacked the privilege.
pub fn permission_denied(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    [
        "permission denied",
        "not authorized",
        "access denied",
        "operation not permitted",
        "must be root",
        "not privileged",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

fn installed(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
}

/// Runs one tool; a failure that mentions privileges is `PermissionDenied`.
fn run(program: &str, args: &[String]) -> io::Result<()> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).output()?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).into_owned() + &String::from_utf8_lossy(&out.stdout);
    if permission_denied(&text) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Err(io::Error::other(text.trim().to_string()))
}

fn lease_tool() -> Option<LeaseTool> {
    let ok = |p: &str, a: &[&str]| {
        installed(p) && Command::new(p).args(a).stdin(Stdio::null()).output().is_ok_and(|o| o.status.success())
    };
    if installed("nmcli")
        && Command::new("nmcli")
            .args(["-t", "-f", "RUNNING", "general"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "running")
    {
        return Some(LeaseTool::NetworkManager);
    }
    if Path::new("/run/systemd/netif/state").exists() && ok("networkctl", &["list"]) {
        return Some(LeaseTool::Networkd);
    }
    installed("dhclient").then_some(LeaseTool::Dhclient)
}

/// The adapters the lease tools may touch: every one but the loopback.
fn adapters() -> Vec<String> {
    crate::sysinfo::network()
        .map(|n| n.interfaces.into_iter().filter(|i| !i.loopback).map(|i| i.name).collect())
        .unwrap_or_default()
}

/// Empties the resolver cache. Nothing to flush (no caching resolver running) is success.
fn flush_dns() -> io::Result<()> {
    if cfg!(target_os = "macos") {
        run("dscacheutil", &["-flushcache".into()])?;
        return run("killall", &["-HUP".into(), "mDNSResponder".into()]);
    }
    if Path::new("/run/systemd/resolve/io.systemd.Resolve").exists() && installed("resolvectl") {
        return run("resolvectl", &["flush-caches".into()]);
    }
    if Path::new("/var/run/nscd/socket").exists() && installed("nscd") {
        return run("nscd", &["-i".into(), "hosts".into()]);
    }
    Ok(())
}

pub fn perform(action: &NetworkAction) -> io::Result<()> {
    let (renew, adapter) = match action {
        NetworkAction::FlushDns => return flush_dns(),
        NetworkAction::Release(a) => (false, a.as_deref()),
        NetworkAction::Renew(a) => (true, a.as_deref()),
    };
    let chosen = matching_adapters(&adapters(), adapter);
    if chosen.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let tool = lease_tool().ok_or(io::ErrorKind::Unsupported)?;
    for (program, args) in lease_plan(tool, renew, &chosen) {
        run(&program, &args)?;
    }
    Ok(())
}

/// The lines of `resolvectl show-cache`, when systemd-resolved runs: `name IN TYPE data`.
pub fn dns_cache() -> Option<Vec<CachedRecord>> {
    if !Path::new("/run/systemd/resolve/io.systemd.Resolve.Monitor").exists() {
        return None;
    }
    let out = Command::new("resolvectl").arg("show-cache").env("LC_ALL", "C").output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_show_cache(&String::from_utf8_lossy(&out.stdout)))
}

/// `example.com IN A 93.184.215.14` → (name, type, data); scope headers and blank lines skipped.
/// Hypothesis: the layout was not checked against a running systemd-resolved.
pub fn parse_show_cache(text: &str) -> Vec<CachedRecord> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let name = w.next()?;
            if w.next()? != "IN" {
                return None;
            }
            let kind = w.next()?;
            let data = w.collect::<Vec<_>>().join(" ");
            Some(CachedRecord { name: name.trim_end_matches('.').to_string(), kind: kind.to_string(), data, ttl: None })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(plan: &[(String, Vec<String>)]) -> Vec<String> {
        plan.iter().map(|(p, a)| format!("{p} {}", a.join(" "))).collect()
    }

    #[test]
    fn lease_plans_per_manager() {
        let eth = vec!["eth0".to_string()];
        assert_eq!(line(&lease_plan(LeaseTool::NetworkManager, true, &eth)), ["nmcli device connect eth0"]);
        assert_eq!(line(&lease_plan(LeaseTool::NetworkManager, false, &eth)), ["nmcli device disconnect eth0"]);
        assert_eq!(line(&lease_plan(LeaseTool::Networkd, true, &eth)), ["networkctl reconfigure eth0"]);
        assert_eq!(line(&lease_plan(LeaseTool::Networkd, false, &eth)), ["networkctl down eth0"]);
        assert_eq!(line(&lease_plan(LeaseTool::Dhclient, false, &eth)), ["dhclient -r eth0"]);
        assert_eq!(line(&lease_plan(LeaseTool::Dhclient, true, &eth)), ["dhclient eth0"]);
    }

    #[test]
    fn adapters_by_name_or_pattern() {
        let all = vec!["eth0".to_string(), "wlan0".to_string(), "enp3s0".to_string()];
        assert_eq!(matching_adapters(&all, None), all);
        assert_eq!(matching_adapters(&all, Some("ETH0")), ["eth0"]);
        assert_eq!(matching_adapters(&all, Some("e*")), ["eth0", "enp3s0"]);
        assert_eq!(matching_adapters(&all, Some("*lan*")), ["wlan0"]);
        assert!(matching_adapters(&all, Some("tun0")).is_empty());
    }

    #[test]
    fn privilege_failures_are_recognised() {
        assert!(permission_denied(
            "Error: Device 'eth0' (/org/…) disconnecting failed: Not authorized to control networking."
        ));
        assert!(permission_denied("Call failed: Access denied"));
        assert!(!permission_denied(
            "Failed to connect to /run/systemd/resolve/io.systemd.Resolve: No such file or directory"
        ));
    }

    #[test]
    fn resolver_cache_lines() {
        let text =
            "Scope protocol=dns interface=eth0\nexample.com IN A 93.184.215.14\nexample.com. IN AAAA 2606:2800::1\n\n";
        assert_eq!(
            parse_show_cache(text),
            vec![
                CachedRecord { name: "example.com".into(), kind: "A".into(), data: "93.184.215.14".into(), ttl: None },
                CachedRecord {
                    name: "example.com".into(),
                    kind: "AAAA".into(),
                    data: "2606:2800::1".into(),
                    ttl: None
                }
            ]
        );
    }
}
