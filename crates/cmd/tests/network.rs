//! The network tools against the real host (`docs/SPEC.md` §6, §8): the host's `ping`, and DNS
//! questions to a fake server on a local UDP port. Nothing here leaves the machine except the one
//! echo `PING` sends to a documentation address (RFC 5737), which nobody answers.
#![cfg(unix)]

use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn cmd(line: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cmd"))
        .args(["/c", line])
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

// Given a target nobody answers and `-w 500`, PING gives up on the echo after half a second, as
// ping.exe does, instead of the host ping's own default of seconds.
#[test]
#[ignore = "OsIntegration: runs the host's ping"]
fn ping_waits_only_as_long_as_w_says() {
    let start = Instant::now();
    let out = cmd("ping -n 1 -w 500 192.0.2.1");
    let elapsed = start.elapsed();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(elapsed < Duration::from_millis(1800), "took {elapsed:?}:\n{text}");
    assert!(text.contains("Pinging 192.0.2.1 with 32 bytes of data:"), "{text}");
    assert!(text.contains("Packets: Sent = 1,"), "{text}");
}

// Given an interval, NETSTAT repeats its output until the reader goes away.
#[test]
#[ignore = "OsIntegration: reads the host's interface counters for two seconds"]
fn netstat_repeats_until_the_output_goes_away() {
    let start = Instant::now();
    let out = cmd("netstat -e 1 | head -n 12");
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.matches("Interface Statistics").count(), 2, "{text}");
    assert!(start.elapsed() < Duration::from_secs(5));
}
