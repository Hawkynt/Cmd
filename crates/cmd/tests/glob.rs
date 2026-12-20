//! Wildcards in the arguments of native programs on Unix (spec §8, "Wildcards for native
//! programs"), end to end through the binary.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder holding `a.md`, `B.MD`, `c.txt`, `.hidden.md` and `sub/d.md`.
fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("glob").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for f in ["a.md", "B.MD", "c.txt", ".hidden.md", "sub/d.md"] {
        std::fs::write(dir.join(f), "").unwrap();
    }
    dir.canonicalize().unwrap()
}

fn run(dir: &Path, line: &str, glob: Option<&str>) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cmd"));
    cmd.args(["/c", line]).current_dir(dir).env_remove("CMD_GLOB");
    if let Some(v) = glob {
        cmd.env("CMD_GLOB", v);
    }
    String::from_utf8_lossy(&cmd.output().unwrap().stdout).into_owned()
}

#[test]
#[ignore = "OsIntegration: spawns printf"]
fn native_programs_get_their_wildcards_expanded() {
    let dir = folder("e2e");
    let p = r#"printf "%s\n" "#;
    assert_eq!(run(&dir, &format!("{p}*.md"), None), "a.md\nB.MD\n");
    assert_eq!(run(&dir, &format!(r#"{p}"*.md""#), None), "*.md\n");
    assert_eq!(run(&dir, &format!("{p}*.xyz"), None), "*.xyz\n");
    assert_eq!(run(&dir, &format!("{p}.*.md"), None), ".hidden.md\n");
    assert_eq!(run(&dir, &format!(r"{p}SUB\*.MD"), None), "sub/d.md\n");
    assert_eq!(run(&dir, &format!("{p}*.md"), Some("0")), "*.md\n");
    assert_eq!(run(&dir, "echo *.md", None), "*.md\n");
}
