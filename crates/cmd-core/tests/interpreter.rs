//! Behaviour of the interpreter against an in-memory host: no file, process or console of the
//! machine running the tests is touched.

use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::rc::Rc;

use cmd_core::host::*;
use cmd_core::{Dialect, Environment, Interpreter, Options};

#[derive(Default)]
struct World {
    /// Upper-cased path → (spelled path, contents; `None` for a directory).
    files: BTreeMap<String, (String, Option<Vec<u8>>)>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    spawned: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Default)]
struct FakeHost(Rc<RefCell<World>>);

struct MemFile {
    world: Rc<RefCell<World>>,
    key: String,
}

impl Write for MemFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut w = self.world.borrow_mut();
        if let Some((_, Some(data))) = w.files.get_mut(&self.key) {
            data.extend_from_slice(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl HostFile for MemFile {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn parent_key(key: &str) -> String {
    match key.rfind('\\') {
        Some(2) => key[..3].to_string(),
        Some(i) => key[..i].to_string(),
        None => key.to_string(),
    }
}

impl FakeHost {
    fn dir(&self, path: &str) -> &Self {
        self.0.borrow_mut().files.insert(path.to_uppercase(), (path.to_string(), None));
        self
    }
    fn file(&self, path: &str, text: &str) -> &Self {
        self.0.borrow_mut().files.insert(path.to_uppercase(), (path.to_string(), Some(text.as_bytes().to_vec())));
        self
    }
    fn stdout(&self) -> String {
        String::from_utf8(self.0.borrow().stdout.clone()).unwrap()
    }
    fn stderr(&self) -> String {
        String::from_utf8(self.0.borrow().stderr.clone()).unwrap()
    }
}

impl Host for FakeHost {
    fn console_write(&mut self, err: bool, data: &[u8]) {
        let mut w = self.0.borrow_mut();
        if err { w.stderr.extend_from_slice(data) } else { w.stdout.extend_from_slice(data) }
    }
    fn console_read_line(&mut self) -> Option<String> {
        None
    }
    fn metadata(&self, path: &str) -> Option<FileInfo> {
        let w = self.0.borrow();
        let key = path.trim_end_matches('\\').to_uppercase();
        let key = if key.len() == 2 { format!("{key}\\") } else { key };
        w.files.get(&key).map(|(_, data)| FileInfo {
            is_dir: data.is_none(),
            size: data.as_ref().map(|d| d.len() as u64).unwrap_or(0),
            executable: false,
            ..FileInfo::default()
        })
    }
    fn canonicalize(&self, path: &str) -> Option<String> {
        self.0.borrow().files.get(&path.to_uppercase()).map(|(spelled, _)| spelled.clone())
    }
    fn read_dir(&self, path: &str) -> io::Result<Vec<DirEntry>> {
        let key = path.to_uppercase();
        let w = self.0.borrow();
        Ok(w.files
            .iter()
            .filter(|(k, _)| **k != key && parent_key(k) == key)
            .map(|(_, (spelled, data))| DirEntry {
                name: spelled.rsplit('\\').next().unwrap().to_string(),
                info: FileInfo {
                    is_dir: data.is_none(),
                    size: data.as_ref().map(|d| d.len() as u64).unwrap_or(0),
                    ..FileInfo::default()
                },
            })
            .collect())
    }
    fn read_file(&self, path: &str) -> io::Result<Vec<u8>> {
        self.0
            .borrow()
            .files
            .get(&path.to_uppercase())
            .and_then(|(_, d)| d.clone())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
    fn create_file(&mut self, path: &str, append: bool) -> io::Result<Box<dyn HostFile>> {
        let key = path.to_uppercase();
        let mut w = self.0.borrow_mut();
        if !w.files.contains_key(&parent_key(&key)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let entry = w.files.entry(key.clone()).or_insert((path.to_string(), Some(Vec::new())));
        if !append {
            entry.1 = Some(Vec::new());
        }
        Ok(Box::new(MemFile { world: self.0.clone(), key }))
    }
    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        self.0.borrow_mut().files.remove(&path.to_uppercase()).map(|_| ()).ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn create_dir(&mut self, path: &str) -> io::Result<()> {
        self.dir(path);
        Ok(())
    }
    fn remove_dir(&mut self, path: &str) -> io::Result<()> {
        self.remove_file(path)
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        let mut w = self.0.borrow_mut();
        let (_, data) = w.files.remove(&from.to_uppercase()).ok_or(io::ErrorKind::NotFound)?;
        w.files.insert(to.to_uppercase(), (to.to_string(), data));
        Ok(())
    }
    fn spawn(&mut self, request: SpawnRequest) -> io::Result<i32> {
        self.0.borrow_mut().spawned.push((request.program, request.args));
        Ok(3)
    }
    fn now(&self) -> LocalTime {
        LocalTime { year: 2026, month: 12, day: 6, hour: 9, minute: 5, second: 7, centisecond: 42, weekday: 0 }
    }
    fn random(&mut self) -> u32 {
        4
    }
}

fn given() -> FakeHost {
    let host = FakeHost::default();
    host.dir("C:\\").dir("C:\\work").dir("C:\\tools").dir("D:\\").dir("D:\\data");
    host
}

fn interpreter(host: &FakeHost, options: Options) -> Interpreter<FakeHost> {
    let env = Environment::from_pairs([("PATH", "C:\\tools")]);
    Interpreter::new(host.clone(), env, "C:\\work", Options { echo: false, ..options })
}

fn run_script(host: &FakeHost, text: &str) -> i32 {
    host.file("C:\\tools\\script.bat", text);
    interpreter(host, Options::default()).run_batch("C:\\tools\\script.bat", "script", " a \"b c\"")
}

#[test]
fn script_parameters_resolve_against_the_script_not_the_current_directory() {
    let host = given();
    run_script(&host, "@echo %~dp0 %~nx0 %~f1 [%~2] %0\r\n");
    assert_eq!(host.stdout(), "C:\\tools\\ script.bat C:\\work\\a [b c] script\n");
}

#[test]
fn each_side_of_a_pipe_runs_in_its_own_environment() {
    let host = given();
    run_script(&host, "@echo off\nset x=1| more\nif defined x (echo leaked) else echo isolated\n");
    assert_eq!(host.stdout(), "isolated\n");
}

#[test]
fn drives_keep_their_own_current_directory() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("cd D:\\data");
    assert_eq!(i.cwd(), "C:\\work");
    i.run_line("D:");
    assert_eq!(i.cwd(), "D:\\data");
    i.run_line("cd /d C:\\tools");
    assert_eq!(i.cwd(), "C:\\tools");
    i.run_line("echo %CD%");
    assert_eq!(host.stdout(), "C:\\tools\n");
}

#[test]
fn programs_receive_their_arguments_split_by_the_c_runtime_rules() {
    let host = given();
    host.file("C:\\tools\\tool.exe", "");
    let mut i = interpreter(&host, Options::default());
    let code = i.run_line("tool \"a b\" c\\\"d");
    assert_eq!(code, 3);
    assert_eq!(
        host.0.borrow().spawned,
        vec![("C:\\tools\\tool.exe".to_string(), vec!["a b".to_string(), "c\"d".to_string()])]
    );
}

#[test]
fn an_unknown_command_sets_errorlevel_9009() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("nosuchthing"), 9009);
    assert!(host.stderr().starts_with("'nosuchthing' is not recognized"));
}

#[test]
fn a_batch_file_run_without_call_does_not_return() {
    let host = given();
    host.file("C:\\tools\\other.bat", "@echo in other\n");
    run_script(&host, "@echo off\nother.bat\necho never\n");
    assert_eq!(host.stdout(), "in other\n");
}

#[test]
fn a_called_batch_file_returns() {
    let host = given();
    host.file("C:\\tools\\other.bat", "@echo in other %1\n");
    run_script(&host, "@echo off\ncall other.bat x\necho back\n");
    assert_eq!(host.stdout(), "in other x\nback\n");
}

#[test]
fn echo_on_shows_each_command_after_the_prompt() {
    let host = given();
    host.file("C:\\tools\\script.bat", "echo hi\n@echo quiet\n");
    let mut i = Interpreter::new(host.clone(), Environment::new(), "C:\\work", Options::default());
    i.run_batch("C:\\tools\\script.bat", "script", "");
    assert_eq!(host.stdout(), "\nC:\\work>echo hi\nhi\nquiet\n");
}

#[test]
fn redirection_writes_files_and_a_missing_directory_is_reported() {
    let host = given();
    run_script(&host, "@echo off\necho one>out.txt\necho two>>out.txt\necho x>nodir\\f.txt\n");
    assert_eq!(host.read_file("C:\\work\\out.txt").unwrap(), b"one\ntwo\n");
    assert_eq!(host.stderr(), "The system cannot find the path specified.\n");
}

#[test]
fn command_com_has_no_extensions() {
    let host = given();
    host.file("C:\\tools\\script.bat", "@echo off\nsetlocal\nset /a x=1+1\necho [%x%]\n");
    let mut i = interpreter(&host, Options { dialect: Dialect::Command, ..Options::default() });
    i.run_batch("C:\\tools\\script.bat", "script", "");
    assert!(host.stderr().starts_with("'setlocal' is not recognized"));
    assert_eq!(host.stdout(), "[]\n");
}

#[test]
fn dynamic_variables() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("echo %DATE%,%TIME%,%CMDEXTVERSION%");
    assert_eq!(host.stdout(), "Sun 12/06/2026, 9:05:07.42,2\n");
}
