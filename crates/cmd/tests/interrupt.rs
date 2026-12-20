//! A real Ctrl+C (SIGINT) against the binary (spec §8, "Interrupting a batch file").
#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn interrupt(pid: u32) {
    // SAFETY: sends a signal to a child this test started.
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGINT);
    }
}

/// Waits up to `limit` for the child; its exit code, or `None` when it is still running (killed).
fn wait(child: &mut std::process::Child, limit: Duration) -> Option<i32> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status.code().unwrap_or(-1));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    None
}

#[test]
#[ignore = "OsIntegration: signals"]
fn sigint_asks_and_y_ends_a_batch_file() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("interrupt");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("loop.bat"), "@echo off\r\n:again\r\nset /a n+=1 >nul\r\ngoto again\r\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cmd"))
        .arg("loop.bat")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"Y\n").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    interrupt(child.id());
    assert!(wait(&mut child, Duration::from_secs(5)).is_some(), "the batch file kept running");
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut out).unwrap();
    assert_eq!(out, "Terminate batch job (Y/N)? Y\n");
}

#[test]
#[ignore = "OsIntegration: signals"]
fn sigint_ends_a_loop_typed_on_the_command_line() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cmd"))
        .args(["/c", "for /l %i in (1,1,1000000000) do @rem"])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    interrupt(child.id());
    assert!(wait(&mut child, Duration::from_secs(5)).is_some(), "the loop kept running");
}
