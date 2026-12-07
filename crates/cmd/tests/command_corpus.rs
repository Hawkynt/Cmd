//! The COMMAND.COM corpus (`tests/corpus-command`, see `docs/SPEC.md`, "Conformance corpus"): every
//! `name.bat` runs as `TEST.BAT` (so `%0` is the same everywhere) under `command /c TEST.BAT`, next
//! to the `_*.bat` helpers, and must print exactly `name.out` — recorded from MS-DOS 6.22.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus-command")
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

fn helpers() -> Vec<PathBuf> {
    fs::read_dir(corpus_dir())
        .expect("corpus directory")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('_')))
        .collect()
}

/// Line-by-line differences, for the failure message.
fn diff(want: &str, got: &str) -> String {
    let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    (0..w.len().max(g.len()))
        .filter(|&i| w.get(i) != g.get(i))
        .map(|i| format!("  line {}: expected {:?}, got {:?}\n", i + 1, w.get(i), g.get(i)))
        .collect()
}

/// Line ends as LF: MS-DOS ends lines with CR LF, some of its programs with CR CR LF (MSCDEX).
fn lf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match line.strip_suffix('\n') {
            Some(body) => {
                out.push_str(body.trim_end_matches('\r'));
                out.push('\n');
            }
            None => out.push_str(line),
        }
    }
    out
}

fn check(run: impl Fn(&str) -> Option<String>) {
    let mut failures = Vec::new();
    let cases = cases();
    assert!(!cases.is_empty(), "no COMMAND corpus case");
    for case in &cases {
        let Some(out) = run(case) else { return };
        let want = fs::read_to_string(corpus_dir().join(format!("{case}.out"))).unwrap_or_default();
        let out = lf(&out);
        if out != want {
            failures.push(format!("--- {case}\n{}", diff(&want, &out)));
        }
    }
    assert!(failures.is_empty(), "{} of {} cases differ:\n{}", failures.len(), cases.len(), failures.join("\n"));
}

/// A fresh folder with the case as `TEST.BAT` and the helpers beside it.
fn sandbox(tag: &str, case: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(tag).join(case);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("sandbox");
    fs::copy(corpus_dir().join(format!("{case}.bat")), dir.join("TEST.BAT")).expect("case");
    // Upper case, as MS-DOS keeps file names.
    for h in helpers() {
        let name = h.file_name().expect("name").to_string_lossy().to_uppercase();
        fs::copy(&h, dir.join(name)).expect("helper");
    }
    dir
}

/// This interpreter as `command` (the dialect follows the program's name).
fn command_binary() -> PathBuf {
    let exe = Path::new(env!("CARGO_BIN_EXE_cmd"));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("command-bin");
    fs::create_dir_all(&dir).expect("bin folder");
    let target = dir.join(if cfg!(windows) { "command.exe" } else { "command" });
    fs::copy(exe, &target).expect("copy as command");
    target
}

#[test]
fn command_corpus_matches_ms_dos() {
    let command = command_binary();
    check(|case| {
        let dir = sandbox("command-corpus", case);
        let out = Command::new(&command)
            .args(["/c", "TEST.BAT"])
            .current_dir(&dir)
            .env("CMD_REGISTRY", dir.join("registry.reg"))
            .env("CMD_CLIPBOARD", dir.join("clipboard.txt"))
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run command");
        drop_substitutions();
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    });
}

/// On Windows a `SUBST` is the system's and outlives the case; remove what a case left behind, so
/// the next one can take the same letter.
fn drop_substitutions() {
    if !cfg!(windows) {
        return;
    }
    let Ok(out) = Command::new("subst").output() else { return };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some((from, to)) = line.split_once(" => ")
            && to.contains("command-corpus")
        {
            let _ = Command::new("subst").args([&from[..2], "/D"]).status();
        }
    }
}

/// The oracle: MS-DOS itself, booted in QEMU from the disk image `CMD_DOS_IMAGE` (a raw image of a
/// hard disk with MS-DOS installed in its first partition; not shipped, see spec §9), with ANSI.SYS
/// loaded as a DOS box on a capable terminal has it. Each case is copied to `C:\T\TEST.BAT` with
/// mtools, `AUTOEXEC.BAT` runs `COMMAND /C TEST.BAT > OUT.TXT`, and
/// the output is read back once `DONE.TXT` appears. With `CORPUS_RECORD` set, the outputs are
/// written there. Needs `qemu-system-i386` (or `CMD_QEMU`) and mtools.
#[test]
#[ignore = "ExternalInterop: needs QEMU, mtools and an MS-DOS disk image (CMD_DOS_IMAGE)"]
fn command_corpus_agrees_with_ms_dos() {
    let Some(image) = std::env::var_os("CMD_DOS_IMAGE").map(PathBuf::from) else {
        eprintln!("CMD_DOS_IMAGE not set; skipping the MS-DOS oracle");
        return;
    };
    let qemu = std::env::var("CMD_QEMU").unwrap_or_else(|_| "qemu-system-i386".into());
    let record = std::env::var_os("CORPUS_RECORD").map(PathBuf::from);
    check(|case| {
        let out = run_in_dos(&image, &qemu, case);
        if let Some(rec) = &record {
            fs::create_dir_all(rec).expect("record folder");
            fs::write(rec.join(format!("{case}.out")), &out).expect("record");
        }
        Some(out)
    });
}

/// Runs one case in MS-DOS and returns its standard output.
fn run_in_dos(image: &Path, qemu: &str, case: &str) -> String {
    let work = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ms-dos").join(case);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).expect("work folder");
    let disk = work.join("disk.img");
    // A sparse copy: the image is mostly empty space.
    let copied = Command::new("cp").arg("--sparse=always").arg(image).arg(&disk).status();
    if !copied.is_ok_and(|s| s.success()) {
        fs::copy(image, &disk).expect("copy image");
    }
    // The first partition's start from the MBR.
    let mbr = fs::read(&disk).map(|b| b[..512].to_vec()).expect("read MBR");
    let lba = u32::from_le_bytes([mbr[454], mbr[455], mbr[456], mbr[457]]) as u64;
    let rc = work.join("mtoolsrc");
    fs::write(&rc, format!("drive c: file=\"{}\" offset={}\n", disk.display(), lba * 512)).expect("mtoolsrc");
    let mtools = |tool: &str, args: &[&str]| {
        Command::new(tool).args(args).env("MTOOLSRC", &rc).env("MTOOLS_NO_VFAT", "1").output().expect(tool)
    };
    let crlf = |text: &str| text.lines().map(|l| format!("{l}\r\n")).collect::<String>();
    mtools("mmd", &["c:/T"]);
    let config = String::from_utf8_lossy(&mtools("mtype", &["c:/CONFIG.SYS"]).stdout).replace("\r\n", "\n");
    let put = |name: &str, text: String| {
        let local = work.join(name.replace('/', "_"));
        fs::write(&local, text).expect("stage");
        mtools("mcopy", &["-o", &local.to_string_lossy(), &format!("c:/{name}")]);
    };
    let source = |p: &Path| fs::read_to_string(p).expect("case");
    if !config.to_ascii_uppercase().contains("ANSI.SYS") {
        put("CONFIG.SYS", crlf(&format!("{config}DEVICE=C:\\DOS\\ANSI.SYS\n")));
    }
    put("T/TEST.BAT", crlf(&source(&corpus_dir().join(format!("{case}.bat")))));
    for h in helpers() {
        let name = h.file_name().expect("name").to_string_lossy().to_uppercase();
        put(&format!("T/{name}"), crlf(&source(&h)));
    }
    put(
        "AUTOEXEC.BAT",
        crlf("@ECHO OFF\nPATH C:\\DOS\nC:\nCD \\T\nCOMMAND /C TEST.BAT > OUT.TXT\nECHO done> C:\\T\\DONE.TXT\n"),
    );
    let mut vm = Command::new(qemu)
        .args(["-m", "16", "-display", "none", "-monitor", "none", "-serial", "none", "-no-reboot"])
        .args(if Path::new("/dev/kvm").exists() { &["-accel", "kvm"][..] } else { &[][..] })
        .arg("-drive")
        .arg(format!("file={},format=raw,cache=writethrough", disk.display()))
        .spawn()
        .expect("start QEMU");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline && !mtools("mdir", &["-b", "c:/T/DONE.TXT"]).status.success() {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let _ = vm.kill();
    let _ = vm.wait();
    let out = mtools("mtype", &["c:/T/OUT.TXT"]).stdout;
    let _ = fs::remove_dir_all(&work);
    lf(&String::from_utf8_lossy(&out))
}
