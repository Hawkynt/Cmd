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
    slept: Vec<u64>,
    keys: Vec<Key>,
    links: Vec<(String, String, LinkKind)>,
    processes: Vec<ProcessInfo>,
    /// Drives that exist but hold no reachable medium.
    not_ready: Vec<char>,
    /// Lines the console answers with.
    lines: Vec<String>,
    /// `FORMAT`: the drive that may be formatted, and the (file system, label, serial) asked for.
    formattable: Option<char>,
    formats: Vec<(String, Option<String>, u32)>,
    erased: u64,
    killed: Vec<(u32, bool)>,
    /// Ctrl+C arrives once stdout holds this many "tick" lines (each fires once, in order).
    interrupt_at_ticks: Vec<usize>,
    /// Ctrl+C arrives on this call of `take_interrupt` (counted from 1).
    interrupt_on_call: Option<usize>,
    interrupt_calls: usize,
    /// The console is a terminal (TIMEOUT refuses anything else).
    interactive: bool,
    /// The console's (columns, rows) when it is a terminal.
    console: Option<(u16, u16)>,
    /// UNC shares (`\\SERVER\SHARE`, upper case) that can be reached; their files are stored
    /// under that prefix.
    shares: Vec<String>,
    /// What `open_document` was asked to open, and in which folder.
    opened: Vec<(String, String)>,
    /// For each spawn: the folder it started in and the window it asked for.
    started: Vec<(String, Option<String>)>,
    /// The saved registry, as `.reg` text.
    registry: Option<String>,
    /// Programs fail to start with this (`Other` as an OS error).
    spawn_error: Option<io::ErrorKind>,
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
    fn console_size(&self) -> Option<(u16, u16)> {
        self.0.borrow().console
    }
    fn is_interactive(&self) -> bool {
        self.0.borrow().interactive
    }
    fn take_interrupt(&mut self) -> bool {
        let mut w = self.0.borrow_mut();
        w.interrupt_calls += 1;
        if w.interrupt_on_call == Some(w.interrupt_calls) {
            return true;
        }
        let ticks = String::from_utf8_lossy(&w.stdout).matches("tick").count();
        if w.interrupt_at_ticks.first().is_some_and(|n| ticks >= *n) {
            w.interrupt_at_ticks.remove(0);
            return true;
        }
        false
    }
    fn console_read_line(&mut self) -> Option<String> {
        let mut w = self.0.borrow_mut();
        if w.lines.is_empty() { None } else { Some(w.lines.remove(0)) }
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
        let mut w = self.0.borrow_mut();
        match w.spawn_error {
            Some(io::ErrorKind::Other) => return Err(io::Error::from_raw_os_error(8)),
            Some(kind) => return Err(kind.into()),
            None => {}
        }
        w.started.push((request.cwd, request.window));
        w.spawned.push((request.program, request.args));
        Ok(3)
    }
    fn sleep(&mut self, milliseconds: u64) {
        self.0.borrow_mut().slept.push(milliseconds);
    }
    fn console_read_key(&mut self, _timeout_ms: Option<u64>) -> Key {
        let mut w = self.0.borrow_mut();
        if w.keys.is_empty() { Key::End } else { w.keys.remove(0) }
    }
    fn create_link(&mut self, link: &str, target: &str, kind: LinkKind) -> io::Result<()> {
        if self.metadata(link).is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.0.borrow_mut().links.push((link.to_string(), target.to_string(), kind));
        Ok(())
    }
    fn processes(&mut self) -> Vec<ProcessInfo> {
        self.0.borrow().processes.clone()
    }
    fn now(&self) -> LocalTime {
        LocalTime { year: 2026, month: 12, day: 6, hour: 9, minute: 5, second: 7, centisecond: 42, weekday: 0 }
    }
    fn random(&mut self) -> u32 {
        4
    }
    fn drives(&self) -> Vec<DriveInfo> {
        let mut letters: Vec<char> = self
            .0
            .borrow()
            .files
            .keys()
            .filter_map(|k| k.strip_suffix(":\\"))
            .filter_map(|k| k.chars().next())
            .collect();
        letters.dedup();
        letters
            .into_iter()
            .map(|letter| DriveInfo { letter, kind: DriveKind::Fixed, state: DriveState::Ready })
            .collect()
    }
    fn registry_load(&self) -> Option<String> {
        self.0.borrow().registry.clone()
    }
    fn registry_save(&mut self, text: &str) -> io::Result<()> {
        self.0.borrow_mut().registry = Some(text.to_string());
        Ok(())
    }
    fn open_document(&mut self, target: &str, cwd: &str) -> io::Result<()> {
        self.0.borrow_mut().opened.push((target.to_string(), cwd.to_string()));
        Ok(())
    }
    fn map_share(&mut self, drive: char, share: Option<&str>) -> io::Result<()> {
        let mut w = self.0.borrow_mut();
        let root = format!("{drive}:\\");
        match share {
            Some(share) => {
                let share = share.to_uppercase();
                if w.files.contains_key(&root) {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                if !w.shares.contains(&share) {
                    return Err(io::ErrorKind::NotFound.into());
                }
                let copies: Vec<_> = w
                    .files
                    .iter()
                    .filter_map(|(k, (spelled, data))| {
                        let rest = k.strip_prefix(&share)?;
                        let rest = rest.trim_start_matches('\\');
                        let spelled_rest = spelled[spelled.len() - rest.len()..].to_string();
                        Some((format!("{root}{rest}"), (format!("{root}{spelled_rest}"), data.clone())))
                    })
                    .collect();
                w.files.insert(root.clone(), (root, None));
                w.files.extend(copies);
            }
            None => w.files.retain(|k, _| !k.starts_with(&root)),
        }
        Ok(())
    }
    fn drive_state(&mut self, drive: char) -> DriveState {
        if self.0.borrow().not_ready.contains(&drive.to_ascii_uppercase()) {
            return DriveState::NotReady;
        }
        match self.metadata(&format!("{drive}:\\")) {
            Some(m) if m.is_dir => DriveState::Ready,
            _ => DriveState::Missing,
        }
    }
    fn memory(&self) -> Option<MemoryInfo> {
        Some(MemoryInfo { total_kib: 16384, available_kib: 14272 })
    }
    fn kill(&mut self, pid: u32, force: bool) -> io::Result<()> {
        self.0.borrow_mut().killed.push((pid, force));
        Ok(())
    }
    fn file_systems(&self) -> Vec<String> {
        vec!["FAT".into(), "FAT32".into(), "EXT4".into()]
    }
    fn format_prepare(&mut self, drive: char, _floppy_bytes: Option<u64>) -> io::Result<FormatTarget> {
        if self.0.borrow().formattable != Some(drive) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(FormatTarget { size: 1_474_560, image: true })
    }
    fn format_erase(&mut self, _drive: char, _offset: u64, len: u64) -> io::Result<()> {
        self.0.borrow_mut().erased += len;
        Ok(())
    }
    fn format_make(&mut self, _drive: char, request: &FormatRequest) -> io::Result<Vec<u8>> {
        self.0.borrow_mut().formats.push((
            request.file_system.clone().unwrap_or_default(),
            request.label.clone(),
            request.serial,
        ));
        // A 1.44 MB FAT12 boot sector: 2847 clusters of 512 bytes.
        let mut b = vec![0u8; 512];
        b[11] = 0;
        b[12] = 2;
        b[13] = 1;
        b[14] = 1;
        b[16] = 2;
        b[17] = 224;
        b[19..21].copy_from_slice(&2880u16.to_le_bytes());
        b[22] = 9;
        b[39..43].copy_from_slice(&request.serial.to_le_bytes());
        b[510] = 0x55;
        b[511] = 0xAA;
        Ok(b)
    }
    fn make_bootable(&mut self, _drive: char) -> io::Result<()> {
        Err(io::ErrorKind::NotFound.into())
    }
    fn os_version(&self) -> OsVersion {
        OsVersion { name: "Ubuntu 24.04.1 LTS".into(), version: "6.8.0-49-generic".into() }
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
    // `cmd /c nosuchthing` itself returns 1; ERRORLEVEL is 9009.
    assert_eq!(i.run_line("nosuchthing"), 1);
    assert_eq!(i.run_line("exit /b %errorlevel%"), 9009);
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
    // cmd.exe re-renders the command: a trailing blank after its arguments.
    assert_eq!(host.stdout(), "\nC:\\work>echo hi \nhi\nquiet\n");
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
    assert!(host.stderr().starts_with("Bad command or file name"));
    assert_eq!(host.stdout(), "[]\n");
}

// Given a host running Ubuntu, VER names it in cmd's shape, so the usual
// `for /f "tokens=2 delims=[]"` idiom still finds the version; COMMAND.COM drops the brackets.
#[test]
fn ver_names_the_host_operating_system() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("ver");
    i.run_line("for /f \"tokens=2 delims=[]\" %v in ('ver') do @echo %v");
    assert_eq!(host.stdout(), "\nUbuntu 24.04.1 LTS [Version 6.8.0-49-generic]\nVersion 6.8.0-49-generic\n");
    let command = given();
    interpreter(&command, Options { dialect: Dialect::Command, ..Options::default() }).run_line("ver");
    assert_eq!(command.stdout(), "\nUbuntu 24.04.1 LTS Version 6.8.0-49-generic\n");
}

// Given an empty floppy drive A: and no drive Q:, cmd names each problem; COMMAND.COM says it
// as MS-DOS did and asks Abort, Retry, Fail? until it gets an answer.
#[test]
fn drives_that_are_missing_or_not_ready_say_so() {
    let host = given();
    host.0.borrow_mut().not_ready.push('A');
    let mut i = interpreter(&host, Options::default());
    i.run_line("A:");
    i.run_line("cd /d Q:\\");
    i.run_line("pushd A:\\x");
    i.run_line("dir A:");
    assert_eq!(
        host.stderr(),
        "The device is not ready.\nThe system cannot find the drive specified.\nThe device is not ready.\nThe device is not ready.\n"
    );
    i.run_line("cd");
    assert_eq!(host.stdout(), "C:\\work\n");

    let dos = given();
    dos.0.borrow_mut().not_ready.push('A');
    dos.0.borrow_mut().keys = vec![Key::Pressed('x'), Key::Pressed('r'), Key::Pressed('f')];
    let mut d = interpreter(&dos, Options { dialect: Dialect::Command, ..Options::default() });
    d.run_line("A:");
    d.run_line("Q:");
    assert_eq!(
        dos.stderr(),
        "\nNot ready reading drive A\nAbort, Retry, Fail?X\n\nNot ready reading drive A\nAbort, Retry, Fail?R\n\
         \nNot ready reading drive A\nAbort, Retry, Fail?F\nInvalid drive specification\n"
    );
}

#[test]
fn dynamic_variables() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("echo %DATE%,%TIME%,%CMDEXTVERSION%");
    assert_eq!(host.stdout(), "Sun 12/06/2026, 9:05:07.42,2\n");
}

// Given `ping -n 6` to the loopback address (the classic batch sleep), then five seconds pass:
// one second between echoes, none after the last.
#[test]
fn ping_to_the_loopback_address_waits_a_second_between_echoes() {
    let host = given();
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("ping -n 6 127.0.0.1 >nul");
    assert_eq!(host.0.borrow().slept, vec![1000; 5]);
    assert_eq!(cmd.errorlevel, 0);
}

// Given console keys, CHOICE skips keys that are not choices and sets the index of the one taken.
#[test]
fn choice_reads_keys_from_the_console() {
    let host = given();
    host.0.borrow_mut().keys = vec![Key::Pressed('q'), Key::Pressed('B')];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("choice /c abc /m \"Pick\"");
    assert_eq!(host.stdout(), "Pick [A,B,C]?B\n");
    assert_eq!(cmd.errorlevel, 2);
}

// Given a timeout and no key, CHOICE takes the default.
#[test]
fn choice_takes_the_default_when_the_time_is_up() {
    let host = given();
    host.0.borrow_mut().keys = vec![Key::TimedOut];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("choice /c yn /t 5 /d n");
    assert_eq!(host.stdout(), "[Y,N]?N\n");
    assert_eq!(cmd.errorlevel, 2);
}

// MKLINK hands the link, the target as written and the kind to the host.
#[test]
fn mklink_creates_each_kind_of_link() {
    let host = given();
    host.file("C:\\work\\t.txt", "x").dir("C:\\work\\d");
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("mklink l t.txt & mklink /d dl d & mklink /h h t.txt & mklink /j j d");
    let links = host.0.borrow().links.clone();
    assert_eq!(
        links,
        vec![
            ("C:\\work\\l".to_string(), "t.txt".to_string(), LinkKind::File),
            ("C:\\work\\dl".to_string(), "d".to_string(), LinkKind::Directory),
            ("C:\\work\\h".to_string(), "C:\\work\\t.txt".to_string(), LinkKind::Hard),
            ("C:\\work\\j".to_string(), "C:\\work\\d".to_string(), LinkKind::Junction),
        ]
    );
}

// TASKLIST shows the host's processes, filters by image name with or without `.exe`, and
// formats them as a table, a list or CSV.
#[test]
fn tasklist_filters_and_formats_the_host_processes() {
    let host = given();
    host.0.borrow_mut().processes = vec![
        ProcessInfo { name: "bash".into(), pid: 7, memory_kib: 4096, parent: 1 },
        ProcessInfo { name: "cmd".into(), pid: 42, memory_kib: 12345, parent: 7 },
    ];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("tasklist /fi \"imagename eq cmd.exe\"");
    cmd.run_line("tasklist /fo csv /nh /fi \"pid ne 42\"");
    cmd.run_line("tasklist /fo list /fi \"imagename eq CMD\"");
    assert_eq!(
        host.stdout(),
        concat!(
            "\n",
            "Image Name                     PID Session Name        Session#    Mem Usage\n",
            "========================= ======== ================ =========== ============\n",
            "cmd                             42 Console                    1     12,345 K\n",
            "\"bash\",\"7\",\"Console\",\"1\",\"4,096 K\"\n",
            "\n",
            "Image Name:   cmd\n",
            "PID:          42\n",
            "Session Name: Console\n",
            "Session#:     1\n",
            "Mem Usage:    12,345 K\n",
        )
    );
}

// XCOPY asks before overwriting; the answer comes from its input.
#[test]
fn xcopy_asks_before_overwriting() {
    let host = given();
    host.file("C:\\work\\a.txt", "new").dir("C:\\work\\out").file("C:\\work\\out\\a.txt", "old");
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("echo n| xcopy a.txt out");
    assert_eq!(host.stderr(), "");
    assert_eq!(host.stdout(), "Overwrite C:\\work\\out\\a.txt (Yes/No/All)? n\n0 File(s) copied\n");
    cmd.run_line("echo y| xcopy a.txt out >nul");
    assert_eq!(host.0.borrow().files["C:\\WORK\\OUT\\A.TXT"].1.as_deref(), Some(&b"new"[..]));
}

// Given a CONFIG.SYS with a startup menu, when COMMAND.COM boots and the user picks 1, then
// %CONFIG% names the chosen block, the common and chosen SET lines are set and AUTOEXEC.BAT runs.
#[test]
fn booting_shows_the_startup_menu_and_runs_autoexec() {
    let host = given();
    host.file(
        "C:\\CONFIG.SYS",
        "[menu]\r\nmenuitem=Normal, Normal start\r\nmenuitem=Games\r\nmenudefault=Games,5\r\n[common]\r\nSET TEMP=C:\\TEMP\r\n\
         [Normal]\r\nSET MODE=normal\r\n[Games]\r\nSET MODE=games\r\n",
    );
    host.file("C:\\AUTOEXEC.BAT", "@echo off\r\necho %CONFIG% %MODE% %TEMP%\r\n");
    host.0.borrow_mut().lines = vec!["1".into()];
    let mut i = interpreter(&host, Options { dialect: Dialect::Command, ..Options::default() });
    i.boot("C:\\CONFIG.SYS");
    assert_eq!(
        host.stdout(),
        "\n   MS-DOS 6.22 Startup Menu\n   ════════════════════════\n\n   1. Normal start\n   2. Games\n\n   Enter a choice: 2\n\
         Normal normal C:\\TEMP\n"
    );
}

// Given a formattable floppy image in A:, FORMAT /Q /V:games /Y makes FAT with the label upper-cased
// and the serial from the clock, and prints cmd.exe's summary; C: and unknown file systems are refused.
#[test]
fn format_makes_a_file_system_and_reports_it() {
    let host = given();
    host.0.borrow_mut().formattable = Some('A');
    let mut i = interpreter(&host, Options::default());
    i.run_line("format a: /q /v:games /y");
    assert_eq!(host.0.borrow().formats, vec![("FAT".to_string(), Some("GAMES".to_string()), 0x1330_10EF)]);
    assert_eq!(host.0.borrow().erased, 0);
    assert_eq!(
        host.stdout(),
        [
            "The type of the file system is FAT.",
            "QuickFormatting 1.44M",
            "Initializing the File Allocation Table (FAT)...",
            "Creating file system structures.",
            "Format complete.",
            "         1.4 MB total disk space.",
            "         1.4 MB are available.",
            "",
            "            512 bytes in each allocation unit.",
            "          2,847 allocation units available on disk.",
            "",
            "             12 bits in each FAT entry.",
            "",
            "Volume Serial Number is 1330-10EF",
            "",
        ]
        .join("\n")
    );
    i.run_line("format c: /y");
    i.run_line("format a: /fs:hfs /y");
    assert_eq!(
        host.stderr(),
        "Cannot format a drive that is not a removable medium or a disk image.\nThe HFS file system is not supported.\n"
    );
    i.run_line("echo %errorlevel%");
    assert!(host.stdout().ends_with("4\n"));
    i.run_line("format a: /fs:ext4 /y > nul");
    assert_eq!(host.0.borrow().formats.last().unwrap().0, "EXT4");
    assert_eq!(host.0.borrow().erased, 1_474_560);
}

// MEM, DELTREE and SYS are COMMAND.COM's; cmd does not know MEM.
#[test]
fn dos_tools_belong_to_command_com() {
    let host = given();
    host.dir("C:\\work\\old").file("C:\\work\\old\\a.txt", "x").dir("C:\\work\\old\\sub");
    let mut d = interpreter(&host, Options { dialect: Dialect::Command, ..Options::default() });
    d.run_line("deltree /y old");
    assert!(host.0.borrow().files.keys().all(|k| !k.contains("OLD")));
    d.run_line("mem");
    d.run_line("sys a:");
    let out = host.stdout();
    assert!(out.starts_with("Deleting old...\n\nMemory Type        Total  =   Used  +   Free\n"));
    assert!(out.contains("Extended (XMS)    15,360K    1,088K   14,272K\n"));
    assert_eq!(host.stderr(), "SYS: syslinux is not installed.\n");

    let cmd = given();
    interpreter(&cmd, Options::default()).run_line("mem");
    assert!(cmd.stderr().starts_with("'mem' is not recognized"));
}

// TASKKILL asks a process to end, or forces it with /F; a name nobody runs is an error (128).
#[test]
fn taskkill_ends_processes_by_number_and_name() {
    let host = given();
    host.0.borrow_mut().processes = vec![
        ProcessInfo { name: "notepad".into(), pid: 41, memory_kib: 1, parent: 1 },
        ProcessInfo { name: "child".into(), pid: 42, memory_kib: 1, parent: 41 },
    ];
    let mut i = interpreter(&host, Options::default());
    i.run_line("taskkill /pid 42");
    i.run_line("taskkill /f /t /im notepad.exe");
    let code = i.run_line("taskkill /im calc.exe");
    assert_eq!(host.0.borrow().killed, vec![(42, false), (42, true), (41, true)]);
    assert_eq!(
        host.stdout(),
        "SUCCESS: Sent termination signal to the process with PID 42.\n\
         SUCCESS: The process with PID 42 (child process of PID 41) has been terminated.\n\
         SUCCESS: The process \"notepad.exe\" with PID 41 has been terminated.\n"
    );
    assert_eq!(host.stderr(), "ERROR: The process \"calc.exe\" not found.\n");
    assert_eq!(code, 128);
}

// ------------------------------------------------------------------ Ctrl+C (spec §8, "Interrupting a batch file")

const LOOP: &str = "@echo off\r\n:again\r\necho tick\r\ngoto again\r\n";

fn interrupted(ticks: &[usize], keys: &str) -> FakeHost {
    let host = given();
    host.file("C:\\tools\\loop.bat", LOOP);
    let mut w = host.0.borrow_mut();
    w.interrupt_at_ticks = ticks.to_vec();
    w.keys = keys.chars().map(Key::Pressed).collect();
    drop(w);
    host
}

#[test]
fn ctrl_c_answered_y_ends_the_batch_file() {
    let host = interrupted(&[3], "Y");
    interpreter(&host, Options::default()).run_batch("C:\\tools\\loop.bat", "loop", "");
    assert_eq!(host.stdout(), "tick\ntick\ntick\nTerminate batch job (Y/N)? Y\n");
}

#[test]
fn ctrl_c_answered_n_goes_on_and_another_key_asks_again() {
    let host = interrupted(&[3, 5], "NxY");
    interpreter(&host, Options::default()).run_batch("C:\\tools\\loop.bat", "loop", "");
    assert_eq!(
        host.stdout(),
        "tick\ntick\ntick\nTerminate batch job (Y/N)? N\ntick\ntick\n\
         Terminate batch job (Y/N)? \nTerminate batch job (Y/N)? Y\n"
    );
}

#[test]
fn ctrl_c_ends_the_calling_batch_files_too() {
    let host = interrupted(&[2], "y");
    host.file("C:\\tools\\outer.bat", "@echo off\r\ncall loop.bat\r\necho after\r\n");
    interpreter(&host, Options::default()).run_batch("C:\\tools\\outer.bat", "outer", "");
    assert_eq!(host.stdout(), "tick\ntick\nTerminate batch job (Y/N)? Y\n");
}

#[test]
fn ctrl_c_outside_a_batch_file_ends_the_command_line_without_asking() {
    let host = interrupted(&[3], "");
    interpreter(&host, Options::default()).run_line("for /l %i in (1,1,10) do @echo tick");
    assert_eq!(host.stdout(), "tick\ntick\ntick\n");
}

#[test]
fn the_question_goes_to_the_console_not_to_redirected_output() {
    let host = interrupted(&[], "Y");
    host.0.borrow_mut().interrupt_on_call = Some(40);
    host.file("C:\\work\\out.txt", "");
    host.file("C:\\tools\\redir.bat", "@echo off\r\n:again\r\n(echo tick)>>C:\\work\\out.txt\r\ngoto again\r\n");
    interpreter(&host, Options::default()).run_batch("C:\\tools\\redir.bat", "redir", "");
    assert_eq!(host.stdout(), "Terminate batch job (Y/N)? Y\n");
    let out = String::from_utf8(host.0.borrow().files["C:\\WORK\\OUT.TXT"].1.clone().unwrap()).unwrap();
    assert!(out.starts_with("tick\n") && !out.contains("Terminate"), "{out}");
}

#[test]
fn command_asks_the_ms_dos_question_on_a_new_line() {
    let host = interrupted(&[1], "Y");
    let options = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    interpreter(&host, options).run_batch("C:\\tools\\loop.bat", "loop", "");
    assert_eq!(host.stdout(), "tick\n\nTerminate batch job (Y/N)?Y\n");
}

// ------------------------------------------------------------------ TIMEOUT (spec §6)

/// A terminal whose key reads answer `keys` in order (`TimedOut` is a second without a key).
fn terminal(keys: Vec<Key>) -> FakeHost {
    let host = given();
    let mut w = host.0.borrow_mut();
    w.interactive = true;
    w.keys = keys;
    drop(w);
    host
}

#[test]
fn timeout_ends_on_a_key() {
    let host = terminal(vec![Key::TimedOut, Key::Pressed('x'), Key::TimedOut]);
    let mut i = interpreter(&host, Options::default());
    let code = i.run_line("timeout /t 10");
    assert_eq!(code, 0);
    assert_eq!(host.0.borrow().keys.len(), 1, "two ticks, then the key ended it");
    let b = "\u{8}".repeat(" seconds, press a key to continue ...".len() + 2);
    assert_eq!(
        host.stdout(),
        format!("\nWaiting for 10 seconds, press a key to continue ...{b} 9 seconds, press a key to continue ...\n")
    );
}

#[test]
fn timeout_nobreak_ignores_keys() {
    let host = terminal(vec![Key::Pressed('x')]);
    let mut i = interpreter(&host, Options::default());
    i.run_line("timeout /t 3 /nobreak >nul");
    assert_eq!(host.0.borrow().slept, vec![1000, 1000, 1000]);
    assert_eq!(host.0.borrow().keys.len(), 1);
}

#[test]
fn timeout_minus_one_waits_for_a_key() {
    let host = terminal(vec![Key::TimedOut, Key::TimedOut, Key::TimedOut, Key::TimedOut, Key::Pressed(' ')]);
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("timeout -1"), 0);
    assert!(host.0.borrow().keys.is_empty());
    assert_eq!(host.stdout(), "\nPress any key to continue ...\n");
}

#[test]
fn timeout_refuses_redirected_input() {
    for (line, interactive) in [("timeout 1 < nul", true), ("timeout 1", false)] {
        let host = terminal(Vec::new());
        host.0.borrow_mut().interactive = interactive;
        let mut i = interpreter(&host, Options::default());
        assert_eq!(i.run_line(line), 1, "{line}");
        assert_eq!(host.stderr(), "ERROR: Input redirection is not supported, exiting the process immediately.\n");
    }
}

// ------------------------------------------------------------------ MORE (spec §6)

/// A console 20 columns by 5 rows and `C:\\work\\in.txt` with the lines "l1" … "l12".
fn paged(keys: &str) -> FakeHost {
    let host = terminal(keys.chars().map(Key::Pressed).collect());
    let text: String = (1..=12).map(|n| format!("l{n}\r\n")).collect();
    host.0.borrow_mut().console = Some((20, 5));
    host.file("C:\\work\\in.txt", &text);
    host
}

const PROMPT: &str = "-- More --";
const ERASE: &str = "\r          \r";

fn lines(range: std::ops::RangeInclusive<u32>) -> String {
    range.map(|n| format!("l{n}\n")).collect()
}

#[test]
fn more_space_shows_the_next_page() {
    let host = paged("  ");
    interpreter(&host, Options::default()).run_line("more in.txt");
    let page = format!("{PROMPT}{ERASE}");
    assert_eq!(host.stdout(), format!("{}{page}{}{page}{}", lines(1..=4), lines(5..=8), lines(9..=12)));
}

#[test]
fn more_enter_shows_one_more_line() {
    let host = paged("\r ");
    interpreter(&host, Options::default()).run_line("more in.txt");
    let page = format!("{PROMPT}{ERASE}");
    assert_eq!(host.stdout(), format!("{}{page}l5\n{page}{}", lines(1..=4), lines(6..=9)) + PROMPT + &rest_after_end());
}

/// When the console has no more keys, MORE erases its prompt and lets the rest through.
fn rest_after_end() -> String {
    format!("{ERASE}{}", lines(10..=12))
}

#[test]
fn more_q_ends() {
    let host = paged("q");
    let code = interpreter(&host, Options::default()).run_line("more in.txt");
    assert_eq!(code, 0);
    assert_eq!(host.stdout(), format!("{}{PROMPT}{ERASE}", lines(1..=4)));
}

#[test]
fn more_counts_long_lines_as_several_rows() {
    let host = paged("q");
    let long = "x".repeat(45);
    host.file("C:\\work\\in.txt", &format!("a\r\n{long}\r\nb\r\nc\r\n"));
    interpreter(&host, Options::default()).run_line("more in.txt");
    assert_eq!(host.stdout(), format!("a\n{long}\n{PROMPT}{ERASE}"));
}

#[test]
fn more_skips_and_shows_n_lines() {
    let host = paged("s2\rp2\r");
    interpreter(&host, Options::default()).run_line("more in.txt");
    let s = format!("{PROMPT}{ERASE}Lines: 2\r        \r");
    // S 2 drops l5 and l6, the page goes on to l10; P 2 shows the last two lines.
    assert_eq!(host.stdout(), format!("{}{s}{}{s}{}", lines(1..=4), lines(7..=10), lines(11..=12)));
}

#[test]
fn more_does_not_page_into_a_file() {
    let host = paged("");
    interpreter(&host, Options::default()).run_line("more < in.txt > out.txt");
    let out = host.read_file("C:\\work\\out.txt").unwrap();
    assert_eq!(String::from_utf8(out).unwrap().replace("\r\n", "\n"), lines(1..=12));
    assert!(!host.stdout().contains(PROMPT));
}

// ------------------------------------------------------------------ PUSHD with UNC paths (spec §5)

/// `\\files\deploy` can be reached and holds `setup.bat`.
fn with_share() -> FakeHost {
    let host = given();
    host.0.borrow_mut().shares.push("\\\\FILES\\DEPLOY".into());
    host.file("\\\\files\\deploy\\setup.bat", "@echo off\r\n");
    host.dir("\\\\files\\deploy\\sub");
    host
}

#[test]
fn pushd_puts_a_share_on_a_free_drive_letter() {
    let host = with_share();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("pushd \\\\files\\deploy"), 0);
    assert_eq!(i.cwd(), "Y:\\");
    i.run_line("dir /b");
    assert_eq!(host.stdout(), "setup.bat\nsub\n");
}

#[test]
fn popd_takes_the_share_off_again() {
    let host = with_share();
    let mut i = interpreter(&host, Options::default());
    i.run_line("pushd \\\\files\\deploy");
    i.run_line("popd");
    assert_eq!(i.cwd(), "C:\\work");
    assert!(host.metadata("Y:\\").is_none());
}

#[test]
fn nested_pushds_count_down() {
    let host = with_share();
    let mut i = interpreter(&host, Options::default());
    i.run_line("pushd \\\\files\\deploy");
    i.run_line("pushd \\\\files\\deploy\\sub");
    assert_eq!(i.cwd(), "X:\\sub");
    i.run_line("popd");
    assert!(host.metadata("X:\\").is_none());
    assert_eq!(i.cwd(), "Y:\\");
    i.run_line("popd");
    assert!(host.metadata("Y:\\").is_none());
}

#[test]
fn cd_refuses_unc_paths() {
    let host = with_share();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("cd \\\\files\\deploy"), 1);
    assert_eq!(host.stderr(), "'\\\\files\\deploy'\nCMD does not support UNC paths as current directories.\n");
    assert_eq!(i.cwd(), "C:\\work");
}

#[test]
fn pushd_of_an_unreachable_share_fails() {
    let host = with_share();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("pushd \\\\nohost\\nothing"), 1);
    assert_eq!(host.stderr(), "The network name cannot be found.\n");
    assert_eq!(i.cwd(), "C:\\work");
    assert!(host.metadata("Y:\\").is_none());
}

// ------------------------------------------------------------------ usage help (spec §6)

#[test]
fn slash_question_mark_shows_usage_instead_of_running() {
    for line in ["dir /?", "xcopy /?", "robocopy /?", "start /?", "findstr /?", "if /?", "for /?", "rem /?", "echo /?"]
    {
        let host = given();
        let mut i = interpreter(&host, Options::default());
        i.run_line(line);
        let word = line.split(' ').next().unwrap().to_uppercase();
        let out = host.stdout();
        assert!(out.lines().any(|l| l.starts_with(&word)), "{line}: {out}");
        assert!(!out.contains("Volume"), "{line} ran: {out}");
        assert_eq!(host.stderr(), "", "{line}");
    }
}

#[test]
fn slash_question_mark_after_another_argument_is_plain_text_for_echo() {
    let host = given();
    interpreter(&host, Options::default()).run_line("echo x /?");
    assert_eq!(host.stdout(), "x /?\n");
}

#[test]
fn help_names_a_command() {
    let (a, b) = (given(), given());
    interpreter(&a, Options::default()).run_line("help dir");
    interpreter(&b, Options::default()).run_line("dir /?");
    assert_eq!(a.stdout(), b.stdout());
    let host = given();
    assert_eq!(interpreter(&host, Options::default()).run_line("help nosuch"), 0);
    assert_eq!(host.stdout(), "This command is not supported by the help utility.  Try \"nosuch /?\".\n");
}

#[test]
fn command_has_its_own_usage_layout() {
    let (a, b) = (given(), given());
    interpreter(&a, Options::default()).run_line("find /?");
    let dos = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    interpreter(&b, dos).run_line("FIND /?");
    assert_ne!(a.stdout(), b.stdout());
    assert!(b.stdout().starts_with("Finds lines"));
}

// ------------------------------------------------------------------ START (spec §6)

fn started(line: &str) -> FakeHost {
    let host = given();
    host.dir("C:\\work\\sub");
    host.file("C:\\work\\report.pdf", "%PDF");
    host.file("C:\\tools\\build.exe", "");
    let env = Environment::from_pairs([("PATH", "C:\\tools"), ("COMSPEC", "C:\\cmd\\cmd.exe")]);
    let mut i = Interpreter::new(host.clone(), env, "C:\\work", Options { echo: false, ..Options::default() });
    i.run_line(line);
    host
}

#[test]
fn start_opens_documents_urls_and_folders() {
    for (line, target) in [
        ("start report.pdf", "C:\\work\\report.pdf"),
        ("start https://example.com", "https://example.com"),
        ("start .", "C:\\work"),
        ("start \"\" sub", "C:\\work\\sub"),
    ] {
        let host = started(line);
        let w = host.0.borrow();
        assert_eq!(w.opened, vec![(target.to_string(), "C:\\work".to_string())], "{line}");
        assert!(w.spawned.is_empty(), "{line}");
    }
}

#[test]
fn start_d_sets_the_working_folder() {
    let host = started("start /wait /d sub build");
    assert_eq!(host.0.borrow().started, vec![("C:\\work\\sub".to_string(), Some("build".to_string()))]);
    let host = started("start /dsub /b build");
    assert_eq!(host.0.borrow().started, vec![("C:\\work\\sub".to_string(), None)]);
}

#[test]
fn start_finds_this_interpreter_as_cmd() {
    let host = started("start /b /wait cmd /c echo hi");
    let w = host.0.borrow();
    assert_eq!(w.spawned[0].0, "C:\\cmd\\cmd.exe");
    assert_eq!(w.spawned[0].1, vec!["/c", "echo", "hi"]);
}

#[test]
fn start_asks_for_a_window_unless_b() {
    let host = started("start \"Build\" build x");
    assert_eq!(host.0.borrow().started[0].1.as_deref(), Some("Build"));
    let host = started("start /b build x");
    assert_eq!(host.0.borrow().started[0].1, None);
}

#[test]
fn start_d_of_a_missing_folder_fails_as_cmd_does() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("start /b /wait /d nosuchdir cmd /c cd"), 9084);
    assert_eq!(host.stderr(), "The current directory is invalid.\n");
}

#[test]
fn start_of_something_missing_says_so() {
    let host = started("start nosuch.exe");
    assert_eq!(host.stderr(), "The system cannot find the file nosuch.exe.\n");
}

// ------------------------------------------------------------------ ASSOC and FTYPE (spec §6)

#[test]
fn an_association_persists_across_sessions_in_the_registry() {
    let host = given();
    let mut first = interpreter(&host, Options::default());
    first.run_line("assoc .zzz=zfile");
    first.run_line("ftype zfile=cmd /c echo opened %1");
    let reg = host.0.borrow().registry.clone().unwrap();
    assert!(reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.zzz]"), "{reg}");
    assert!(reg.contains("[HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\zfile\\shell\\open\\command]"), "{reg}");
    host.0.borrow_mut().stdout.clear();
    let mut second = interpreter(&host, Options::default());
    second.run_line("assoc .zzz");
    second.run_line("ftype zfile");
    assert_eq!(host.stdout(), ".zzz=zfile\nzfile=cmd /c echo opened %1\n");
    second.run_line("assoc .zzz=");
    assert_eq!(interpreter(&host, Options::default()).run_line("assoc .zzz"), 1);
}

#[test]
fn a_file_runs_by_its_association() {
    let host = given();
    host.file("C:\\work\\t.zzz", "x");
    host.file("C:\\tools\\viewer.exe", "");
    let mut i = interpreter(&host, Options::default());
    i.run_line("assoc .zzz=zfile");
    i.run_line("ftype zfile=viewer \"%1\" [%*] %2");
    i.run_line("t.zzz a b");
    let w = host.0.borrow();
    assert_eq!(w.spawned.last().unwrap().0, "C:\\tools\\viewer.exe");
    assert_eq!(w.spawned.last().unwrap().1, vec!["C:\\work\\t.zzz", "[", "a", "b]", "a"]);
}

#[test]
fn spawn_failures_speak_cmd_exe() {
    for (kind, message, code) in [
        (io::ErrorKind::PermissionDenied, "Access is denied.\n".to_string(), 5),
        (
            io::ErrorKind::Other,
            "This version of C:\\tools\\bad.exe is not compatible with the version of Windows you're running. Check your computer's system information and then contact the software publisher.\n".to_string(),
            216,
        ),
    ] {
        let host = given();
        host.file("C:\\tools\\bad.exe", "");
        host.0.borrow_mut().spawn_error = Some(kind);
        let mut i = interpreter(&host, Options::default());
        assert_eq!(i.run_line("bad.exe"), code);
        assert_eq!(host.stderr(), message);
    }
}
