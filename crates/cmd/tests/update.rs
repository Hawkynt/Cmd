//! `update.sh`, `cmd --update` and `cmd --update-from-source` (spec §8, "Installing and
//! updating"), against releases and a repository served from local files.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn fresh(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("update").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A `file://` URL of a local path (curl rejects a blank in one).
fn url(path: &Path) -> String {
    format!("file://{}", path.display()).replace(' ', "%20")
}

fn has(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

fn text(out: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

/// The work folders left under the cache: none, once a run has ended.
fn leftovers(cache: &Path) -> Vec<String> {
    std::fs::read_dir(cache.join("cmd"))
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// A release server in a folder: `releases.json` (newest first) and one package per tag, whose
/// `cmd` prints its tag.
fn releases(dir: &Path, list: &[(&str, bool)]) {
    let mut json = String::from("[");
    for (i, (tag, pre)) in list.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            r#"{{"tag_name": "{tag}", "name": "x, y", "draft": false, "prerelease": {pre}, "assets": [{{"name": "cmd-linux-x64.tar.gz"}}]}}"#
        ));
        let stage = dir.join("stage").join(tag);
        std::fs::create_dir_all(&stage).unwrap();
        let cmd = stage.join("cmd");
        std::fs::write(&cmd, format!("#!/bin/sh\necho {tag}\n")).unwrap();
        Command::new("chmod").arg("755").arg(&cmd).status().unwrap();
        let assets = dir.join("download").join(tag);
        std::fs::create_dir_all(&assets).unwrap();
        let ok = Command::new("tar")
            .arg("-czf")
            .arg(assets.join("cmd-linux-x64.tar.gz"))
            .arg("-C")
            .arg(&stage)
            .arg("cmd")
            .status()
            .unwrap();
        assert!(ok.success());
    }
    json.push(']');
    std::fs::write(dir.join("releases.json"), json).unwrap();
}

fn update_sh(dir: &Path, bin: &Path, args: &[&str]) -> Output {
    Command::new("sh")
        .arg(repo_root().join("update.sh"))
        .arg("--bin-dir")
        .arg(bin)
        .args(args)
        .env("CMD_RELEASES_API", url(&dir.join("releases.json")))
        .env("CMD_DOWNLOAD_URL", url(&dir.join("download")))
        .env("CMD_PLATFORM", "linux-x64")
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .output()
        .unwrap()
}

fn installed(bin: &Path) -> String {
    let out = Command::new(bin.join("cmd")).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn update_sh_installs_the_newest_stable_release_once() {
    if !has("curl") || !has("tar") {
        eprintln!("no curl or tar; skipping");
        return;
    }
    let dir = fresh("stable");
    releases(&dir, &[("nightly-20261215", true), ("v20261210", false), ("v20261101", false)]);
    let bin = dir.join("bin");

    let out = update_sh(&dir, &bin, &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(installed(&bin), "v20261210");
    assert_eq!(std::fs::read_to_string(bin.join(".cmd-release")).unwrap(), "tag=v20261210\ndate=20261210\n");
    assert_eq!(std::fs::read_link(bin.join("command")).unwrap(), Path::new("cmd"));
    assert!(leftovers(&dir.join("cache")).is_empty());

    let again = update_sh(&dir, &bin, &[]);
    assert!(again.status.success());
    assert!(text(&again).contains("cmd is up to date (v20261210)."), "{}", text(&again));

    let nightly = update_sh(&dir, &bin, &["--channel", "nightly", "--no-link"]);
    assert!(nightly.status.success(), "{}", text(&nightly));
    assert_eq!(installed(&bin), "nightly-20261215");
}

#[test]
fn update_sh_falls_back_to_the_newest_nightly_and_force_reinstalls() {
    if !has("curl") || !has("tar") {
        eprintln!("no curl or tar; skipping");
        return;
    }
    let dir = fresh("fallback");
    releases(&dir, &[("nightly-20261207", true), ("nightly-20261201", true)]);
    let bin = dir.join("bin");
    assert!(update_sh(&dir, &bin, &[]).status.success());
    assert_eq!(installed(&bin), "nightly-20261207");

    std::fs::write(bin.join("cmd"), "#!/bin/sh\necho changed\n").unwrap();
    assert!(text(&update_sh(&dir, &bin, &[])).contains("up to date"));
    assert_eq!(installed(&bin), "changed");
    assert!(update_sh(&dir, &bin, &["--force"]).status.success());
    assert_eq!(installed(&bin), "nightly-20261207");
}

#[test]
fn update_sh_refuses_a_host_without_a_package() {
    let dir = fresh("platform");
    let out = Command::new("sh")
        .arg(repo_root().join("update.sh"))
        .arg("--bin-dir")
        .arg(dir.join("bin"))
        .env("CMD_PLATFORM", "linux-riscv64")
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text(&out).contains("No release package for linux-riscv64; build it with cmd --update-from-source."),
        "{}",
        text(&out)
    );
}

/// A script that records the arguments it was given in `$RECORD` and ends with `$CODE`.
const RECORDER: &str = "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$RECORD\"\nexit ${CODE:-0}\n";

fn the_binary_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_cmd")).canonicalize().unwrap().parent().unwrap().to_path_buf()
}

#[test]
fn cmd_update_runs_update_sh_from_a_folder_it_removes() {
    if !has("curl") {
        eprintln!("no curl; skipping");
        return;
    }
    let dir = fresh("cmd-update");
    std::fs::write(dir.join("update.sh"), RECORDER).unwrap();
    for code in [0, 3] {
        let out = Command::new(env!("CARGO_BIN_EXE_cmd"))
            .args(["--update", "--channel", "nightly"])
            .env("CMD_UPDATE_SCRIPT_URL", url(&dir.join("update.sh")))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("RECORD", dir.join("args"))
            .env("CODE", code.to_string())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{}", text(&out));
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert_eq!(args, format!("--bin-dir\n{}\n--channel\nnightly\n", the_binary_dir().display()));
        assert!(leftovers(&dir.join("cache")).is_empty());
    }
}

#[test]
fn cmd_update_from_source_runs_install_sh_of_a_clone_it_removes() {
    if !has("git") {
        eprintln!("no git; skipping");
        return;
    }
    let dir = fresh("cmd-source");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("install.sh"), RECORDER).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{}", text(&ok));
    };
    git(&["init", "-q"]);
    git(&["add", "install.sh"]);
    git(&["commit", "-q", "-m", "install"]);

    let out = Command::new(env!("CARGO_BIN_EXE_cmd"))
        .args(["--update-from-source", "--no-link"])
        .env("CMD_REPO_URL", url(&repo))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("RECORD", dir.join("args"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    assert_eq!(args, format!("--bin-dir\n{}\n--no-link\n", the_binary_dir().display()));
    assert!(leftovers(&dir.join("cache")).is_empty());
}

#[test]
#[ignore = "Slow: builds the release binary from this checkout"]
fn install_sh_builds_and_installs_this_checkout() {
    let dir = fresh("install");
    let bin = dir.join("bin");
    let out = Command::new("sh")
        .arg(repo_root().join("install.sh"))
        .arg("--bin-dir")
        .arg(&bin)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let version = Command::new(bin.join("cmd")).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("cmd "));
    let release = std::fs::read_to_string(bin.join(".cmd-release")).unwrap();
    assert!(release.starts_with("tag=source-"), "{release}");
    assert!(bin.join("command").exists());
}
