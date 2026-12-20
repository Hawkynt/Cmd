//! Streaming pipes (`docs/SPEC.md` §5.2), observed through the real binary and real Unix programs.
//! Each case only terminates, or only shows its output early, when the pipe streams.
#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn cmd() -> &'static str {
    env!("CARGO_BIN_EXE_cmd")
}

fn workdir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pipes").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs `cmd /c line` and returns stdout and stderr; panics when it takes longer than `limit`,
/// which is what a pipe that buffers an endless producer does.
fn run(name: &str, line: &str, limit: Duration) -> (String, String) {
    let mut child = Command::new(cmd())
        .args(["/c", line])
        .current_dir(workdir(name))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            panic!("`{line}` did not finish within {limit:?}: the pipe does not stream");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

// Given an endless program on the left and a program that stops reading on the right,
// when they are piped, then the pipe ends as soon as the right side has what it needs.
#[test]
fn two_programs_stream() {
    let (out, _) = run("two-programs", "yes | head -n 2", Duration::from_secs(10));
    assert_eq!(out, "y\ny\n");
}

// Given a chain of programs, then all of them run at once.
#[test]
fn a_chain_of_programs_streams() {
    let (out, _) = run("chain", "yes | head -n 1000 | wc -l", Duration::from_secs(10));
    assert_eq!(out.trim(), "1000");
}

// Given an endless internal producer on the left and a program on the right,
// when the program stops reading, then the producer is told once and stops.
#[test]
fn an_internal_producer_stops_when_its_reader_is_gone() {
    let (out, err) = run("internal-left", "(for /l %i in (1,0,2) do @echo y) | head -n 1", Duration::from_secs(10));
    // The block runs in a child as `( for … do @echo y )`, so each line ends in the blank before `)`.
    assert_eq!(out, "y \n");
    assert_eq!(err.matches("The process tried to write to a nonexistent pipe.").count(), 1, "stderr: {err}");
}

// Given an internal block on the left and a program on the right, then the block still runs in a
// child interpreter, as cmd.exe runs it: its lines come out with the blank of `( echo a & echo b )`.
#[test]
fn an_internal_side_feeding_a_program_runs_in_a_child() {
    let (out, _) = run("internal-to-program", "(echo a& echo b) | cat", Duration::from_secs(10));
    assert_eq!(out, "a \nb \n");
}

// Given an endless program on the left and an internal filter on the right that stops early,
// then the program on the left is ended by the closed pipe.
#[test]
fn a_program_feeding_an_internal_reader_streams() {
    let (out, _) = run("internal-right", "printf 'a\\nb\\nc\\n' | find /c \"b\"", Duration::from_secs(10));
    assert_eq!(out.trim(), "1");
}

// Given a pipe, then ERRORLEVEL afterwards is the right side's.
#[test]
fn errorlevel_comes_from_the_right_side() {
    let (out, _) = run(
        "errorlevel",
        "(true | false && echo ok || echo failed) & (false | true && echo ok || echo failed)",
        Duration::from_secs(10),
    );
    assert_eq!(out, "failed\nok \n");
}

// Given a pipe of programs inside FOR /F, then its output is captured as before.
#[test]
fn a_streaming_pipe_inside_for_f_is_captured() {
    let (out, _) = run("for-f", "for /f %a in ('printf \"b\\na\\n\" ^| sort') do @echo [%a]", Duration::from_secs(10));
    assert_eq!(out, "[a]\n[b]\n");
}

// Given a slow program feeding FIND, then FIND prints each match as it arrives,
// long before the program has finished.
#[test]
#[ignore = "Slow: waits for a three-second producer"]
fn find_answers_line_by_line() {
    let mut child = Command::new(cmd())
        .args(["/c", "sh -c \"echo first; sleep 3; echo second\" | find \"first\""])
        .current_dir(workdir("find-line-by-line"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_millis(1500)).expect("FIND held its output back");
    assert_eq!(line, "first\n");
    child.wait().unwrap();
}

// Given an endless internal producer and an internal reader that takes one line, when they are
// piped, then the producer runs in a child interpreter, is told once that its reader is gone, and
// the pipe ends.
#[test]
fn two_internal_sides_stream() {
    let (out, err) =
        run("internal-both", "(for /l %i in (1,0,2) do @echo y) | set /p first=& echo done", Duration::from_secs(10));
    assert_eq!(out, "done\n");
    assert_eq!(err.matches("The process tried to write to a nonexistent pipe.").count(), 1, "stderr: {err}");
}

// Given an internal left side that pauses between two lines and an internal filter on the right,
// then the filter shows the first line while the left side is still running.
#[test]
#[ignore = "Slow: waits for a two-second producer"]
fn an_internal_reader_sees_an_internal_writer_line_by_line() {
    let mut child = Command::new(cmd())
        .args(["/c", "(echo first& ping -n 3 127.0.0.1 >nul& echo second) | find /v \"zz\""])
        .current_dir(workdir("internal-line-by-line"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_millis(1500)).expect("the left side's output was held back");
    assert_eq!(line.trim_end(), "first");
    child.wait().unwrap();
}
