//! `cmd --shell-init`: what a batch file SETs and where it CDs stays in the calling Unix shell
//! (spec §8, "Back to the calling shell").

#[cfg(unix)]
#[test]
fn a_batch_file_changes_the_calling_shell_like_cmd_exe() {
    use std::process::Command;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("shell-env");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("env.bat"), "@echo off\r\nset FOO=it's set\r\nset QZGONE=\r\ncd sub\r\n").unwrap();
    let script = format!(
        r#"eval "$('{}' --shell-init sh)"; cmd env.bat; echo "[$FOO] [${{QZGONE-unset}}] [${{PWD##*/}}]""#,
        env!("CARGO_BIN_EXE_cmd")
    );
    let Ok(out) = Command::new("sh").arg("-c").arg(script).current_dir(&dir).env("QZGONE", "1").output() else {
        eprintln!("no sh; skipping");
        return;
    };
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), "[it's set] [unset] [sub]");
}
