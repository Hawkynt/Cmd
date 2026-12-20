//! UNC paths on Unix through a `CMD_UNC` mapping (spec §8, "UNC paths"), end to end through the
//! binary.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

#[test]
fn pushd_dir_and_type_reach_a_mapped_share() {
    let share = Path::new(env!("CARGO_TARGET_TMPDIR")).join("unc-share");
    let _ = std::fs::remove_dir_all(&share);
    std::fs::create_dir_all(share.join("Sub")).unwrap();
    std::fs::write(share.join("Setup.txt"), "hi\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_cmd"))
        .args(["/c", r"pushd \\files\deploy & cd & dir /b & type \\FILES\Deploy\setup.txt & popd & dir /b Y:\"])
        .env("CMD_UNC", format!(r"\\Files\Deploy={}", share.display()))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout, "Y:\\\nSetup.txt\nSub\nhi\n");
    assert_eq!(String::from_utf8_lossy(&out.stderr), "The system cannot find the drive specified.\n");
}
