//! The conformance corpus (`tests/corpus`, see `docs/SPEC.md`, "Conformance corpus"): every
//! `name.bat` (or `name.cmd`) runs in a fresh copy of the corpus directory and must print exactly
//! `name.out` and exit with `name.exit` (0 when absent).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus")
}

fn cases() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(corpus_dir())
        .expect("corpus directory")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| (n.ends_with(".bat") || n.ends_with(".cmd")) && !n.starts_with('_'))
        .collect();
    names.sort();
    names
}

/// A fresh working copy of the corpus for one case.
fn sandbox(tag: &str, case: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(tag).join(case);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("sandbox");
    for entry in fs::read_dir(corpus_dir()).expect("corpus").filter_map(Result::ok) {
        if entry.path().is_file() {
            fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy");
        }
    }
    dir
}

/// The case's name without its `.bat`/`.cmd` extension, which names its `.out` and `.exit`.
fn stem(case: &str) -> &str {
    &case[..case.len() - 4]
}

fn expected(case: &str) -> (String, i32) {
    let case = stem(case);
    let out = fs::read_to_string(corpus_dir().join(format!("{case}.out"))).unwrap_or_default();
    let exit = fs::read_to_string(corpus_dir().join(format!("{case}.exit")))
        .map(|s| s.trim().parse().unwrap_or(0))
        .unwrap_or(0);
    (out, exit)
}

fn check(tag: &str, run: impl Fn(&Path, &str) -> Option<(String, i32)>, skip: impl Fn(&str) -> bool) {
    let mut failures = Vec::new();
    let mut ran = 0;
    for case in cases() {
        if skip(&case) {
            continue;
        }
        let dir = sandbox(tag, &case);
        let Some((out, code)) = run(&dir, &case) else { return };
        ran += 1;
        let (want_out, want_code) = expected(&case);
        // A line ends in LF, CR LF or, from some Windows tools (reg.exe), CR CR LF.
        let out = out.replace("\r\r\n", "\n").replace("\r\n", "\n");
        // Unix keeps only the low 8 bits of an exit status (9009 arrives as 49); Windows keeps all.
        if out != want_out || code & 0xff != want_code & 0xff {
            failures.push(format!(
                "--- {}: exit {code} (expected {want_code})\n{}",
                stem(&case),
                diff(&want_out, &out)
            ));
        }
        let _ = fs::remove_dir_all(&dir);
    }
    assert!(ran > 0, "no corpus case ran");
    assert!(failures.is_empty(), "{} of {ran} corpus cases differ:\n{}", failures.len(), failures.join("\n"));
}

fn diff(want: &str, got: &str) -> String {
    let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let mut out = String::new();
    for i in 0..w.len().max(g.len()) {
        let (a, b) = (w.get(i).copied(), g.get(i).copied());
        if a != b {
            out.push_str(&format!(
                "  line {}: expected {:?}, got {:?}\n",
                i + 1,
                a.unwrap_or("<none>"),
                b.unwrap_or("<none>")
            ));
        }
    }
    // Lines can agree while the texts do not: a stray CR before a line end, a missing last line end.
    if out.is_empty() && want != got {
        let at = want.bytes().zip(got.bytes()).take_while(|(a, b)| a == b).count();
        let near = |s: &str| s.get(at.saturating_sub(20)..(at + 20).min(s.len())).unwrap_or("").to_string();
        out.push_str(&format!("  byte {at}: expected …{:?}…, got …{:?}…\n", near(want), near(got)));
    }
    out
}

#[test]
fn corpus_matches_the_recorded_cmd_behaviour() {
    check(
        "corpus",
        |dir, case| {
            // The registry and the clipboard stay in the sandbox.
            let output = Command::new(env!("CARGO_BIN_EXE_cmd"))
                .arg(case)
                .current_dir(dir)
                .env("CMD_REGISTRY", dir.join("registry.reg"))
                .env("CMD_CLIPBOARD", dir.join("clipboard.txt"))
                .output()
                .expect("run cmd");
            Some((String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code().unwrap_or(-1)))
        },
        |_| false,
    );
}

/// The installed Wine's major version (`wine-11.22` → 11).
fn wine_major() -> Option<u32> {
    let out = Command::new("wine").arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().strip_prefix("wine-")?.split(['.', ' ']).next()?.parse().ok()
}

/// The `:: wine-min: N` of a case: older Wine versions are known to get it wrong.
fn wine_min(source: &str) -> u32 {
    source
        .lines()
        .find_map(|l| l.trim().strip_prefix(":: wine-min:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// The oracle: Wine's cmd (LGPL) must agree with every case not marked `:: wine-differs:`, and with
/// the cases marked `:: wine-min: N` when the installed Wine is at least version N.
#[test]
#[ignore = "ExternalInterop: needs wine"]
fn corpus_agrees_with_wine_cmd() {
    let Some(major) = wine_major() else {
        eprintln!("wine not installed; skipping the oracle");
        return;
    };
    check(
        "oracle",
        |dir, case| {
            let output = Command::new("wine")
                .args(["cmd", "/c", case])
                .current_dir(dir)
                .env("WINEDEBUG", "-all")
                .output()
                .ok()?;
            Some((String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code().unwrap_or(-1)))
        },
        |case| {
            // A case may be stored in an OEM code page, so it is not necessarily UTF-8.
            let source = String::from_utf8_lossy(&fs::read(corpus_dir().join(case)).unwrap_or_default()).into_owned();
            source.contains(":: wine-differs:") || wine_min(&source) > major
        },
    );
}

/// The ground truth: Windows' own cmd.exe must agree with every case. With `CORPUS_RECORD` set to a
/// folder, it also writes what cmd.exe printed there as `name.out`/`name.exit` (and its stderr as
/// `name.err`), so a new case is
/// recorded from the real thing (ci.yml keeps that folder as an artifact).
#[test]
#[ignore = "ExternalInterop: needs Windows' own cmd.exe"]
fn corpus_agrees_with_windows_cmd() {
    if !cfg!(windows) {
        eprintln!("not on Windows; skipping the cmd.exe oracle");
        return;
    }
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let cmd_exe = Path::new(&system).join("System32").join("cmd.exe");
    let record = std::env::var_os("CORPUS_RECORD").map(PathBuf::from);
    if let Some(dir) = &record {
        fs::create_dir_all(dir).expect("record folder");
    }
    check(
        "windows",
        |dir, case| {
            let output = Command::new(&cmd_exe).args(["/d", "/c", case]).current_dir(dir).output().ok()?;
            let out = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
            let code = output.status.code().unwrap_or(-1);
            if let Some(rec) = &record {
                fs::write(rec.join(format!("{}.out", stem(case))), &out).expect("record");
                // Not compared (the corpus is stdout only), but it shows cmd.exe's message texts.
                fs::write(rec.join(format!("{}.err", stem(case))), &output.stderr).expect("record");
                if code != 0 {
                    fs::write(rec.join(format!("{}.exit", stem(case))), format!("{code}\n")).expect("record");
                }
            }
            Some((out, code))
        },
        |_| false,
    );
}
