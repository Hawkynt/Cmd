//! The conformance corpus (`tests/corpus`, see `docs/SPEC.md`, "Conformance corpus"): every
//! `name.bat` runs in a fresh copy of the corpus directory and must print exactly `name.out` and
//! exit with `name.exit` (0 when absent).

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
        .filter(|n| n.ends_with(".bat") && !n.starts_with('_'))
        .map(|n| n.trim_end_matches(".bat").to_string())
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

fn expected(case: &str) -> (String, i32) {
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
        let out = out.replace("\r\n", "\n");
        // Unix keeps only the low 8 bits of an exit status (9009 arrives as 49); Windows keeps all.
        if out != want_out || code & 0xff != want_code & 0xff {
            failures.push(format!("--- {case}: exit {code} (expected {want_code})\n{}", diff(&want_out, &out)));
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
    out
}

#[test]
fn corpus_matches_the_recorded_cmd_behaviour() {
    check(
        "corpus",
        |dir, case| {
            let output = Command::new(env!("CARGO_BIN_EXE_cmd"))
                .arg(format!("{case}.bat"))
                .current_dir(dir)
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
                .args(["cmd", "/c", &format!("{case}.bat")])
                .current_dir(dir)
                .env("WINEDEBUG", "-all")
                .output()
                .ok()?;
            Some((String::from_utf8_lossy(&output.stdout).into_owned(), output.status.code().unwrap_or(-1)))
        },
        |case| {
            let source = fs::read_to_string(corpus_dir().join(format!("{case}.bat"))).unwrap_or_default();
            source.contains(":: wine-differs:") || wine_min(&source) > major
        },
    );
}
