//! Downloads a URL for `CERTUTIL -urlcache` with the host's `curl`, else `wget` (spec §8).

use std::io;
use std::process::{Command, Output, Stdio};

use cmd_core::host::DownloadError;

/// The URL schemes certutil.exe downloads from.
const PROTOCOLS: &str = "=http,https,ftp";

/// What curl's exit code (curl(1), *EXIT CODES*) and the HTTP status it reported mean.
fn curl_result(exit: Option<i32>, status: &str, body: Vec<u8>) -> Result<Vec<u8>, DownloadError> {
    match (exit, status.trim().parse::<u16>()) {
        (Some(0), Ok(code)) if code >= 400 => Err(DownloadError::Status(code)),
        (Some(0), _) => Ok(body),
        (Some(6), _) => Err(DownloadError::UnknownHost),
        (Some(7 | 28), _) => Err(DownloadError::NoConnection),
        _ => Err(DownloadError::Other),
    }
}

/// What wget's exit code (wget(1), *EXIT STATUS*) and its messages mean.
fn wget_result(exit: Option<i32>, messages: &str, body: Vec<u8>) -> Result<Vec<u8>, DownloadError> {
    // `-S` prints each answer's status line, indented; the last one counts after redirections.
    let status = messages
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("HTTP/")?.split_whitespace().nth(1)?.parse::<u16>().ok())
        .next_back();
    match (exit, status) {
        (Some(0), _) => Ok(body),
        (Some(8), Some(code)) => Err(DownloadError::Status(code)),
        (Some(4), _) if messages.contains("resolve") => Err(DownloadError::UnknownHost),
        (Some(4), _) => Err(DownloadError::NoConnection),
        _ => Err(DownloadError::Other),
    }
}

/// Runs a tool; `None` when the host does not have it.
fn run(tool: &str, args: &[&str], url: &str) -> Option<Result<Output, DownloadError>> {
    let result = Command::new(tool).args(args).args(["--", url]).env("LC_ALL", "C").stdin(Stdio::null()).output();
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        other => Some(other.map_err(|_| DownloadError::Other)),
    }
}

/// The contents of `url`.
pub fn fetch(url: &str) -> Result<Vec<u8>, DownloadError> {
    let curl = ["-sL", "--connect-timeout", "20", "--proto", PROTOCOLS, "-w", "%{stderr}%{http_code}"];
    if let Some(out) = run("curl", &curl, url) {
        let out = out?;
        return curl_result(out.status.code(), &String::from_utf8_lossy(&out.stderr), out.stdout);
    }
    if let Some(out) = run("wget", &["-S", "-T", "20", "-t", "1", "-O", "-"], url) {
        let out = out?;
        return wget_result(out.status.code(), &String::from_utf8_lossy(&out.stderr), out.stdout);
    }
    Err(DownloadError::NoTool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_failures_are_told_apart() {
        assert_eq!(curl_result(Some(0), "200", b"x".to_vec()), Ok(b"x".to_vec()));
        assert_eq!(curl_result(Some(0), "404", b"page".to_vec()), Err(DownloadError::Status(404)));
        assert_eq!(curl_result(Some(6), "000", Vec::new()), Err(DownloadError::UnknownHost));
        assert_eq!(curl_result(Some(7), "000", Vec::new()), Err(DownloadError::NoConnection));
        assert_eq!(curl_result(None, "", Vec::new()), Err(DownloadError::Other));
    }

    #[test]
    fn wget_failures_are_told_apart() {
        let moved = "  HTTP/1.1 302 Found\n  HTTP/1.1 404 Not Found\nERROR 404: Not Found.\n";
        assert_eq!(wget_result(Some(8), moved, Vec::new()), Err(DownloadError::Status(404)));
        let unknown = "wget: unable to resolve host address 'nosuch.invalid'";
        assert_eq!(wget_result(Some(4), unknown, Vec::new()), Err(DownloadError::UnknownHost));
        assert_eq!(wget_result(Some(4), "failed: Connection refused.", Vec::new()), Err(DownloadError::NoConnection));
        assert_eq!(wget_result(Some(0), "", b"x".to_vec()), Ok(b"x".to_vec()));
    }
}
