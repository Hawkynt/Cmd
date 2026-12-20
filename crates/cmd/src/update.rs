//! `cmd --update` and `cmd --update-from-source` (spec §8, "Installing and updating"): run the
//! repository's `update.sh` or a fresh clone's `install.sh` from a folder under the user's cache
//! directory, aimed at the folder of the running binary, and remove the folder again.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the new binary comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The newest release package, through `update.sh`.
    Release,
    /// A shallow clone of the repository, built by its `install.sh`.
    Repository,
}

/// The `update.sh` of the `main` branch.
const UPDATE_SCRIPT_URL: &str = "https://raw.githubusercontent.com/Hawkynt/Cmd/main/update.sh";
/// The repository `--update-from-source` clones.
const REPO_URL: &str = "https://github.com/Hawkynt/Cmd.git";

/// A program and its arguments, built apart from running them so the plan can be tested.
#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub program: String,
    pub args: Vec<OsString>,
}

impl Step {
    fn new(program: &str, args: impl IntoIterator<Item = impl Into<OsString>>) -> Self {
        Self { program: program.into(), args: args.into_iter().map(Into::into).collect() }
    }
}

/// How the script gets into `work`: a download (`curl`, else `wget`) or a shallow clone.
pub fn fetch_step(source: Source, url: &str, work: &Path, has_curl: bool) -> Step {
    match source {
        Source::Release if has_curl => {
            Step::new("curl", [OsString::from("-fsSL"), "-o".into(), work.join("update.sh").into(), url.into()])
        }
        Source::Release => {
            Step::new("wget", [OsString::from("-q"), "-O".into(), work.join("update.sh").into(), url.into()])
        }
        Source::Repository => Step::new(
            "git",
            [
                OsString::from("clone"),
                "--depth".into(),
                "1".into(),
                "--quiet".into(),
                url.into(),
                work.join("src").into(),
            ],
        ),
    }
}

/// The script run after fetching it, pointed at `bin_dir`, with the user's options appended.
pub fn script_step(source: Source, work: &Path, bin_dir: &Path, options: &[String]) -> Step {
    let script = match source {
        Source::Release => work.join("update.sh"),
        Source::Repository => work.join("src").join("install.sh"),
    };
    let mut args = vec![script.into_os_string(), "--bin-dir".into(), bin_dir.as_os_str().to_owned()];
    args.extend(options.iter().map(OsString::from));
    Step { program: "sh".into(), args }
}

/// A folder that is removed when it goes out of scope, whatever happened in it.
struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new, empty folder under `$XDG_CACHE_HOME/cmd` (`~/.cache/cmd`).
fn work_dir() -> std::io::Result<WorkDir> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| std::io::Error::other("neither XDG_CACHE_HOME nor HOME is set"))?
        .join("cmd");
    std::fs::create_dir_all(&cache)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = cache.join(format!("update-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir)?;
    Ok(WorkDir(dir))
}

fn installed(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

/// Runs one step; `Err` carries the exit code to end with.
fn run_step(step: &Step) -> Result<(), i32> {
    match Command::new(&step.program).args(&step.args).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(status.code().unwrap_or(1)),
        Err(_) => {
            eprintln!("cmd: {} is not installed.", step.program);
            Err(1)
        }
    }
}

/// `cmd --update` / `cmd --update-from-source`: the exit code of the script, or 1.
pub fn run(source: Source, options: &[String]) -> i32 {
    if cfg!(windows) {
        eprintln!("cmd: --update is only available on Unix hosts.");
        return 1;
    }
    let Some(bin_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) else {
        eprintln!("cmd: cannot tell where this cmd is installed.");
        return 1;
    };
    let work = match work_dir() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("cmd: cannot create a work folder: {e}");
            return 1;
        }
    };
    let (variable, default) = match source {
        Source::Release => ("CMD_UPDATE_SCRIPT_URL", UPDATE_SCRIPT_URL),
        Source::Repository => ("CMD_REPO_URL", REPO_URL),
    };
    let url = std::env::var(variable).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string());
    let has_curl = source == Source::Release && installed("curl");
    if source == Source::Release && !has_curl && !installed("wget") {
        eprintln!("cmd: curl is not installed.");
        return 1;
    }
    let steps = [fetch_step(source, &url, &work.0, has_curl), script_step(source, &work.0, &bin_dir, options)];
    for step in &steps {
        if let Err(code) = run_step(step) {
            return code;
        }
    }
    0
}

// The plans name Unix paths; the switches exist on Unix hosts only.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn args(step: &Step) -> Vec<String> {
        step.args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_release_update_downloads_update_sh_and_runs_it_for_this_binary() {
        let work = Path::new("/c/update-1");
        let fetch = fetch_step(Source::Release, "https://x/update.sh", work, true);
        assert_eq!(fetch.program, "curl");
        assert_eq!(args(&fetch), ["-fsSL", "-o", "/c/update-1/update.sh", "https://x/update.sh"]);
        let run = script_step(Source::Release, work, Path::new("/bin dir"), &["--force".into()]);
        assert_eq!(run.program, "sh");
        assert_eq!(args(&run), ["/c/update-1/update.sh", "--bin-dir", "/bin dir", "--force"]);
    }

    #[test]
    fn without_curl_wget_downloads() {
        let fetch = fetch_step(Source::Release, "u", Path::new("/w"), false);
        assert_eq!(fetch.program, "wget");
        assert_eq!(args(&fetch), ["-q", "-O", "/w/update.sh", "u"]);
    }

    #[test]
    fn a_source_update_clones_shallowly_and_runs_install_sh() {
        let work = Path::new("/w");
        let fetch = fetch_step(Source::Repository, "https://x/repo.git", work, true);
        assert_eq!(fetch.program, "git");
        assert_eq!(args(&fetch), ["clone", "--depth", "1", "--quiet", "https://x/repo.git", "/w/src"]);
        let run = script_step(Source::Repository, work, Path::new("/b"), &[]);
        assert_eq!(args(&run), ["/w/src/install.sh", "--bin-dir", "/b"]);
    }
}
