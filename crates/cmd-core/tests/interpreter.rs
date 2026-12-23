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
    /// PID → the names of its loaded modules.
    modules: Vec<(u32, Vec<String>)>,
    /// Drives that exist but hold no reachable medium.
    not_ready: Vec<char>,
    /// Lines the console answers with.
    lines: Vec<String>,
    /// A terminal is attached: `>con` writes to it (kept as the file `TERMINAL`).
    terminal: bool,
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
    /// The clock may be set, and the times it was set to.
    may_set_clock: bool,
    clock_set: Vec<LocalTime>,
    /// What `volume` reports for every drive.
    volume: Option<VolumeInfo>,
    /// Letters in use, and those `MOUNTVOL /S` gave the EFI system partition (`None`: there is none).
    letters: Vec<char>,
    system_partition: Option<Vec<char>>,
    /// What `MOUNTVOL /N` and `/E` asked for, and how often `/R` ran.
    automount: Vec<bool>,
    stale_removed: usize,
    /// Who runs the session.
    identity: Option<Identity>,
    /// Programs fail to start with this (`Other` as an OS error).
    spawn_error: Option<io::ErrorKind>,
    /// What the host's ping reports, and the requests it was given.
    ping_events: Vec<PingEvent>,
    ping_requests: Vec<PingRequest>,
    /// The DNS server's records: (name, type, data); a name it has none of is NXDOMAIN.
    zone: Vec<(String, u16, Vec<u8>)>,
    /// The (server, name, type) of each DNS question asked.
    questions: Vec<(std::net::SocketAddr, String, u16)>,
    network: Option<NetworkInfo>,
    actions: Vec<NetworkAction>,
    action_result: Option<io::ErrorKind>,
    dns_cache: Option<Vec<CachedRecord>>,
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
    fn is_terminal(&self) -> bool {
        self.key == "TERMINAL"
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
    fn bytes(&self, path: &str, bytes: &[u8]) -> &Self {
        self.0.borrow_mut().files.insert(path.to_uppercase(), (path.to_string(), Some(bytes.to_vec())));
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
    fn assign_system_partition(&mut self, drive: char) -> io::Result<()> {
        let mut w = self.0.borrow_mut();
        if w.letters.contains(&drive) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        w.system_partition.as_mut().ok_or(io::ErrorKind::NotFound)?.push(drive);
        Ok(())
    }
    fn remove_stale_drives(&mut self) {
        self.0.borrow_mut().stale_removed += 1;
    }
    fn set_automount(&mut self, on: bool) {
        self.0.borrow_mut().automount.push(on);
    }
    fn identity(&self) -> Option<Identity> {
        self.0.borrow().identity.clone()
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
    fn open_terminal(&mut self) -> Option<Box<dyn HostFile>> {
        let mut w = self.0.borrow_mut();
        if !w.terminal {
            return None;
        }
        w.files.entry("TERMINAL".into()).or_insert(("TERMINAL".into(), Some(Vec::new())));
        Some(Box::new(MemFile { world: self.0.clone(), key: "TERMINAL".into() }))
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
    fn process_modules(&mut self, pid: u32) -> Vec<String> {
        self.0.borrow().modules.iter().find(|(p, _)| *p == pid).map(|(_, m)| m.clone()).unwrap_or_default()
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
    fn set_clock(&mut self, time: LocalTime) -> io::Result<()> {
        let mut w = self.0.borrow_mut();
        if !w.may_set_clock {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        w.clock_set.push(time);
        Ok(())
    }
    fn volume(&mut self, _drive: char) -> Option<VolumeInfo> {
        self.0.borrow().volume.clone()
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
    fn network(&self) -> Option<NetworkInfo> {
        self.0.borrow().network.clone()
    }
    fn udp_exchange(&mut self, server: std::net::SocketAddr, request: &[u8], _timeout_ms: u64) -> io::Result<Vec<u8>> {
        let (name, kind, end) = question(request);
        let mut w = self.0.borrow_mut();
        w.questions.push((server, name.clone(), kind));
        let known = w.zone.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&name));
        let records: Vec<&(String, u16, Vec<u8>)> =
            w.zone.iter().filter(|(n, k, _)| n.eq_ignore_ascii_case(&name) && *k == kind).collect();
        // Header: the request's id, a recursive non-authoritative response, NXDOMAIN when unknown.
        let mut m = request[..2].to_vec();
        m.extend([0x81, if known { 0x80 } else { 0x83 }, 0, 1]);
        m.extend((records.len() as u16).to_be_bytes());
        m.extend([0, 0, 0, 0]);
        m.extend(&request[12..end]);
        for (_, kind, data) in records {
            m.extend([0xC0, 12]);
            m.extend(kind.to_be_bytes());
            m.extend([0, 1, 0, 0, 0x0E, 0x10]);
            m.extend((data.len() as u16).to_be_bytes());
            m.extend(data);
        }
        Ok(m)
    }
    fn network_action(&mut self, action: &NetworkAction) -> io::Result<()> {
        let mut w = self.0.borrow_mut();
        w.actions.push(action.clone());
        match w.action_result {
            Some(kind) => Err(kind.into()),
            None => Ok(()),
        }
    }
    fn dns_cache(&self) -> Option<Vec<CachedRecord>> {
        self.0.borrow().dns_cache.clone()
    }
    fn ping_start(&mut self, request: &PingRequest) -> io::Result<PingId> {
        self.0.borrow_mut().ping_requests.push(request.clone());
        Ok(1)
    }
    fn ping_next(&mut self, _ping: PingId) -> Option<PingEvent> {
        let mut w = self.0.borrow_mut();
        if w.ping_events.is_empty() { None } else { Some(w.ping_events.remove(0)) }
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

/// The name and type a DNS query asks, and where its question ends.
fn question(m: &[u8]) -> (String, u16, usize) {
    let (mut labels, mut i) = (Vec::new(), 12);
    while m[i] != 0 {
        let len = m[i] as usize;
        labels.push(String::from_utf8_lossy(&m[i + 1..i + 1 + len]).into_owned());
        i += 1 + len;
    }
    (labels.join("."), u16::from_be_bytes([m[i + 1], m[i + 2]]), i + 5)
}

/// A domain name in DNS wire form, uncompressed.
fn wire(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.split('.').filter(|l| !l.is_empty()) {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
    }
    out.push(0);
    out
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
fn find_with_an_empty_string_matches_no_line() {
    let host = given();
    run_script(&host, "@echo off\n(echo a& echo b) | find /v \"\"\n(echo c) | find \"\"\necho %errorlevel%\n");
    assert_eq!(host.stdout(), "a\nb\n1\n");
}

#[test]
fn a_called_batch_file_sees_the_callers_for_variable_only_inside_its_own_for_body() {
    let host = given();
    host.file("C:\\tools\\other.bat", "@for %%x in (.) do echo [%%a][%%x]\n@echo [%%a]\n");
    run_script(&host, "@echo off\nfor %%a in (one) do call other.bat\necho [%%a]\n");
    assert_eq!(host.stdout(), "[one][.]\n[%a]\n[%a]\n");
}

#[test]
fn the_callers_loop_keeps_substituting_after_a_call_inside_it() {
    let host = given();
    host.file("C:\\tools\\other.bat", "@for %%x in (.) do @rem %%a\n");
    run_script(&host, "@echo off\nfor %%a in (1 2 3) do (call other.bat\necho %%a)\n");
    assert_eq!(host.stdout(), "1\n2\n3\n");
}

#[test]
fn cmd_codepage_selects_the_oem_page_a_batch_file_is_read_in() {
    let host = given();
    host.bytes("C:\\tools\\box.bat", b"@echo \xC4\xD5\r\n");
    let env = Environment::from_pairs([("PATH", "C:\\tools"), ("CMD_CODEPAGE", "850")]);
    let mut i = Interpreter::new(host.clone(), env, "C:\\work", Options { echo: false, ..Options::default() });
    i.run_batch("C:\\tools\\box.bat", "box", "");
    assert_eq!(host.stdout(), "\u{2500}\u{0131}\n");
}

#[test]
fn chcp_rereads_the_running_batch_file_in_the_page_it_selects() {
    let host = given();
    host.bytes(
        "C:\\tools\\box.bat",
        b"@echo off\r\necho \xD5\r\nchcp 850\r\necho \xD5\r\nchcp 1\r\necho %errorlevel%\r\n",
    );
    interpreter(&host, Options::default()).run_batch("C:\\tools\\box.bat", "box", "");
    assert_eq!(host.stdout(), "\u{2552}\nActive code page: 850\n\u{0131}\n1\n");
    assert_eq!(host.stderr(), "Invalid code page\n");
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

// Given a remote target, PING hands the translated request to the host's ping and prints what it
// reports in ping.exe's format; a TTL-expired reply counts as received, as with ping.exe.
#[test]
fn ping_to_a_remote_host_prints_the_host_pings_events_as_ping_exe_does() {
    let host = given();
    let from = |s: &str| s.parse().unwrap();
    host.0.borrow_mut().ping_events = vec![
        PingEvent::Start { address: from("93.184.215.14") },
        PingEvent::Reply { from: from("93.184.215.14"), bytes: 32, time_ms: 18.6, ttl: Some(55) },
        PingEvent::Timeout,
        PingEvent::Reply { from: from("93.184.215.14"), bytes: 32, time_ms: 0.4, ttl: Some(55) },
        PingEvent::TtlExpired { from: from("10.0.0.1") },
    ];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("ping -n 4 -w 500 -i 9 example.com");
    assert_eq!(
        host.stdout(),
        "\nPinging example.com [93.184.215.14] with 32 bytes of data:\n\
         Reply from 93.184.215.14: bytes=32 time=18ms TTL=55\n\
         Request timed out.\n\
         Reply from 93.184.215.14: bytes=32 time<1ms TTL=55\n\
         Reply from 10.0.0.1: TTL expired in transit.\n\
         \nPing statistics for 93.184.215.14:\n\
         \x20   Packets: Sent = 4, Received = 3, Lost = 1 (25% loss),\n\
         Approximate round trip times in milli-seconds:\n\
         \x20   Minimum = 0ms, Maximum = 18ms, Average = 9ms\n"
    );
    assert_eq!(cmd.errorlevel, 0);
    let request = host.0.borrow().ping_requests[0].clone();
    assert_eq!((request.count, request.timeout_ms, request.ttl), (Some(4), 500, Some(9)));

    host.0.borrow_mut().ping_events = vec![PingEvent::UnknownHost];
    cmd.run_line("ping nosuch.invalid");
    assert!(
        host.stdout()
            .ends_with("Ping request could not find host nosuch.invalid. Please check the name and try again.\n")
    );
    assert_eq!(cmd.errorlevel, 1);
}

// Given -type=, NSLOOKUP asks for that type and lists the records as nslookup.exe does: a tab
// after the owner name, the root as (root), "Non-authoritative answer:" on stderr, ERRORLEVEL 0
// even for a name that does not exist; an unknown type falls back to the address lookup.
#[test]
fn nslookup_asks_for_the_type_given_and_lists_its_records() {
    let host = given();
    let mx = |preference: u16, exchange: &str| [preference.to_be_bytes().to_vec(), wire(exchange)].concat();
    let txt = |text: &str| [vec![text.len() as u8], text.as_bytes().to_vec()].concat();
    host.0.borrow_mut().zone = vec![
        ("8.8.8.8.in-addr.arpa".into(), 12, wire("dns.google")),
        ("example.com".into(), 15, mx(0, "")),
        ("mail.test".into(), 15, mx(10, "mx1.mail.test")),
        ("mail.test".into(), 15, mx(20, "mx2.mail.test")),
        ("example.com".into(), 16, txt("v=spf1 -all")),
        ("example.com".into(), 1, vec![93, 184, 215, 14]),
        ("example.com".into(), 1, vec![93, 184, 215, 15]),
    ];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("nslookup -type=mx mail.test 8.8.8.8");
    cmd.run_line("nslookup -q=MX example.com 8.8.8.8");
    cmd.run_line("nslookup -querytype=txt example.com 8.8.8.8");
    assert_eq!(
        host.stdout(),
        "Server:  dns.google\nAddress:  8.8.8.8\n\n\
         mail.test\tMX preference = 10, mail exchanger = mx1.mail.test\n\
         mail.test\tMX preference = 20, mail exchanger = mx2.mail.test\n\
         Server:  dns.google\nAddress:  8.8.8.8\n\n\
         example.com\tMX preference = 0, mail exchanger = (root)\n\
         Server:  dns.google\nAddress:  8.8.8.8\n\n\
         example.com\ttext =\n\n\t\"v=spf1 -all\"\n"
    );
    assert_eq!(host.stderr(), "Non-authoritative answer:\n".repeat(3));
    assert_eq!(cmd.errorlevel, 0);

    host.0.borrow_mut().stdout.clear();
    host.0.borrow_mut().stderr.clear();
    cmd.run_line("nslookup -type=bogus example.com 8.8.8.8");
    cmd.run_line("nslookup -type=mx nosuch.invalid 8.8.8.8");
    assert_eq!(
        host.stdout(),
        "Server:  dns.google\nAddress:  8.8.8.8\n\n\
         Name:    example.com\nAddresses:  93.184.215.14\n\t  93.184.215.15\n\n\
         Server:  dns.google\nAddress:  8.8.8.8\n\n"
    );
    assert_eq!(
        host.stderr(),
        "Non-authoritative answer:\nunknown query type: bogus\n\
         *** dns.google can't find nosuch.invalid: Non-existent domain\n"
    );
    assert_eq!(cmd.errorlevel, 0);
}

// Given `-` and a server, NSLOOKUP reads commands from stdin: `set type=`, a name, `exit`.
#[test]
fn nslookup_without_a_name_reads_commands_interactively() {
    let host = given();
    host.0.borrow_mut().zone = vec![("example.com".into(), 15, [vec![0, 5], wire("mx.example.com")].concat())];
    host.file("C:\\work\\cmds.txt", "set type=mx\r\nexample.com\r\nexit\r\n");
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("nslookup - 8.8.4.4 <cmds.txt");
    assert_eq!(
        host.stdout(),
        "Default Server:  UnKnown\nAddress:  8.8.4.4\n\n> > Server:  UnKnown\nAddress:  8.8.4.4\n\n\
         example.com\tMX preference = 5, mail exchanger = mx.example.com\n> "
    );
}

// Given `-port=` and `-timeout=`, the questions go to that port.
#[test]
fn nslookup_asks_on_the_port_given() {
    let host = given();
    host.0.borrow_mut().zone = vec![("example.com".into(), 1, vec![10, 0, 0, 1])];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("nslookup -port=5353 -timeout=1 -retry=0 example.com 127.0.0.1");
    let w = host.0.borrow();
    assert!(w.questions.iter().all(|(server, _, _)| server.port() == 5353));
    assert!(host.stdout().ends_with("Name:    example.com\nAddress:  10.0.0.1\n\n"));
}

// Given /FLUSHDNS, /RELEASE and /RENEW, IPCONFIG asks the host and reports as ipconfig.exe does:
// success, a lack of privilege, no adapter that matches.
#[test]
fn ipconfig_flushes_releases_and_renews_through_the_host() {
    let host = given();
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("ipconfig /flushdns");
    assert_eq!(host.stdout(), "\nWindows IP Configuration\n\nSuccessfully flushed the DNS Resolver Cache.\n");
    assert_eq!(cmd.errorlevel, 0);

    host.0.borrow_mut().action_result = Some(io::ErrorKind::PermissionDenied);
    cmd.run_line("ipconfig /release eth0");
    assert_eq!(host.stderr(), "The requested operation requires elevation.\n");
    assert_eq!(cmd.errorlevel, 1);

    host.0.borrow_mut().stderr.clear();
    host.0.borrow_mut().action_result = Some(io::ErrorKind::NotFound);
    cmd.run_line("ipconfig /renew tun*");
    assert_eq!(host.stderr(), "The operation failed as no adapter is in the state permissible for this operation.\n");
    assert_eq!(
        host.0.borrow().actions,
        vec![
            NetworkAction::FlushDns,
            NetworkAction::Release(Some("eth0".into())),
            NetworkAction::Renew(Some("tun*".into()))
        ]
    );
}

// Given /DISPLAYDNS, IPCONFIG lists the resolver cache, or says it cannot.
#[test]
fn ipconfig_displays_the_resolver_cache() {
    let host = given();
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("ipconfig /displaydns");
    assert_eq!(host.stdout(), "\nWindows IP Configuration\n\n");
    assert_eq!(host.stderr(), "Could not display the DNS Resolver Cache.\n");
    assert_eq!(cmd.errorlevel, 1);

    host.0.borrow_mut().stdout.clear();
    host.0.borrow_mut().dns_cache = Some(vec![CachedRecord {
        name: "example.com".into(),
        kind: "A".into(),
        data: "93.184.215.14".into(),
        ttl: Some(300),
    }]);
    cmd.run_line("ipconfig /displaydns");
    assert_eq!(
        host.stdout(),
        "\nWindows IP Configuration\n\n\
         \x20   example.com\n\
         \x20   ----------------------------------------\n\
         \x20   Record Name . . . . . : example.com\n\
         \x20   Record Type . . . . . : 1\n\
         \x20   Time To Live  . . . . : 300\n\
         \x20   Data Length . . . . . : 4\n\
         \x20   Section . . . . . . . : Answer\n\
         \x20   A (Host) Record . . . : 93.184.215.14\n\n\n"
    );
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

fn on_console(session: u32) -> ProcessInfo {
    ProcessInfo { session_kind: SessionKind::Console, session, running: true, ..ProcessInfo::default() }
}

/// A daemon, a shell of alice's at the console and one of a remote login.
fn three_sessions() -> Vec<ProcessInfo> {
    let named = |name: &str, pid, memory_kib, user: &str, cpu_seconds, base| ProcessInfo {
        name: name.into(),
        pid,
        memory_kib,
        user: Some(user.into()),
        cpu_seconds,
        ..base
    };
    let remote = ProcessInfo { session_kind: SessionKind::Remote, ..on_console(4800) };
    vec![
        named("sshd", 10, 8_000, "root", 0, ProcessInfo { running: true, ..ProcessInfo::default() }),
        named("bash", 42, 100_001, "alice", 1, on_console(4711)),
        named("vim", 50, 100_000, "bob", 3_661, ProcessInfo { running: false, ..remote }),
    ]
}

// TASKLIST tells services, console and remote sessions apart, filters by them, and shows /V's columns.
#[test]
fn tasklist_shows_sessions_and_verbose_columns() {
    let host = given();
    host.0.borrow_mut().processes = three_sessions();
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("set COMPUTERNAME=box");
    let mut run = |line: &str| {
        cmd.run_line(line);
        std::mem::take(&mut host.0.borrow_mut().stdout)
    };
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    assert_eq!(
        text(run("tasklist /nh")),
        concat!(
            "\n",
            "sshd                            10 Services                   0      8,000 K\n",
            "bash                            42 Console                 4711    100,001 K\n",
            "vim                             50 RDP-Tcp#4800            4800    100,000 K\n",
        )
    );
    assert_eq!(
        text(run("tasklist /fi \"sessionname eq services\" /nh /fo csv")),
        "\"sshd\",\"10\",\"Services\",\"0\",\"8,000 K\"\n"
    );
    assert_eq!(
        text(run("tasklist /fi \"memusage gt 100000\" /nh /fo csv")),
        "\"bash\",\"42\",\"Console\",\"4711\",\"100,001 K\"\n"
    );
    assert_eq!(
        text(run("tasklist /v /fo csv /nh /fi \"imagename eq bash\"")),
        "\"bash\",\"42\",\"Console\",\"4711\",\"100,001 K\",\"Running\",\"box\\alice\",\"0:00:01\",\"N/A\"\n"
    );
    assert_eq!(
        text(run("tasklist /v /fo list /fi \"username eq box\\bob\"")),
        concat!(
            "\n",
            "Image Name:   vim\n",
            "PID:          50\n",
            "Session Name: RDP-Tcp#4800\n",
            "Session#:     4800\n",
            "Mem Usage:    100,000 K\n",
            "Status:       Unknown\n",
            "User Name:    box\\bob\n",
            "CPU Time:     1:01:01\n",
            "Window Title: N/A\n",
        )
    );
    let verbose = text(run("tasklist /v /fi \"pid eq 42\""));
    let widths: Vec<usize> = verbose.lines().map(|l| l.chars().count()).collect();
    assert_eq!(widths, [0, 229, 229, 229]);
}

// /M lists the loaded modules, /SVC knows no services, and wrong options say what tasklist.exe says.
#[test]
fn tasklist_modules_services_and_errors() {
    let host = given();
    host.0.borrow_mut().processes = three_sessions();
    host.0.borrow_mut().modules = vec![(42, vec!["libc.so.6".into(), "ld.so".into()]), (50, vec!["ld.so".into()])];
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("tasklist /m /nh");
    cmd.run_line("tasklist /m libc* /fo csv");
    cmd.run_line("tasklist /m /fo list /fi \"modules eq libc.so.6\"");
    cmd.run_line("tasklist /svc /fo csv /nh /fi \"pid eq 10\"");
    cmd.run_line("tasklist /apps");
    cmd.run_line("tasklist /m nosuch.so");
    let pad = |line: &str| format!("{line:<79}\n");
    assert_eq!(
        host.stdout(),
        [
            "\n",
            &pad("sshd                            10 N/A"),
            &pad("bash                            42 libc.so.6, ld.so"),
            &pad("vim                             50 ld.so"),
            "\"Image Name\",\"PID\",\"Modules\"\n\"bash\",\"42\",\"libc.so.6\"\n",
            "\nImage Name:   bash\nPID:          42\nModules:      libc.so.6\n              ld.so\n",
            "\"sshd\",\"10\",\"N/A\"\n",
            "INFO: No tasks are running which match the specified criteria.\n",
            "INFO: No tasks are running which match the specified criteria.\n",
        ]
        .concat()
    );
    let syntax = "ERROR: Invalid syntax. ";
    for (line, error) in [
        ("tasklist /m /v", format!("{syntax}/V, /M and /SVC options cannot be used together.")),
        ("tasklist /fi", format!("{syntax}Value expected for '/fi'.")),
        ("tasklist /fo xml", format!("{syntax}'xml' value is not allowed for '/fo' option.")),
        ("tasklist /fo list /nh", format!("{syntax}/NH option is allowed only for \"TABLE\" and \"CSV\" formats.")),
        ("tasklist /nh /nh", format!("{syntax}'/nh' option is not allowed more than '1' time(s).")),
        ("tasklist bogus", "ERROR: Invalid argument/option - 'bogus'.".to_string()),
    ] {
        host.0.borrow_mut().stderr.clear();
        cmd.run_line(line);
        assert_eq!(host.stderr(), format!("{error}\nType \"TASKLIST /?\" for usage.\n"), "{line}");
    }
    host.0.borrow_mut().stderr.clear();
    cmd.run_line("tasklist /fi \"status eq bogus\" & echo %errorlevel%");
    assert_eq!(host.stderr(), "ERROR: The search filter cannot be recognized.\n");
}

// TASKLIST shows the host's processes, filters by image name with or without `.exe`, and
// formats them as a table, a list or CSV.
#[test]
fn tasklist_filters_and_formats_the_host_processes() {
    let host = given();
    host.0.borrow_mut().processes = vec![
        ProcessInfo { name: "bash".into(), pid: 7, memory_kib: 4096, parent: 1, ..on_console(1) },
        ProcessInfo { name: "cmd".into(), pid: 42, memory_kib: 12345, parent: 7, ..on_console(1) },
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

// XCOPY's answer A overwrites the files left too; the input ending at a question ends with 2.
#[test]
fn xcopy_overwrites_the_rest_after_all() {
    let host = given();
    host.dir("C:\\work\\src").file("C:\\work\\src\\a.txt", "new a").file("C:\\work\\src\\b.txt", "new b");
    host.dir("C:\\work\\out").file("C:\\work\\out\\a.txt", "old").file("C:\\work\\out\\b.txt", "old");
    let mut cmd = interpreter(&host, Options::default());
    cmd.run_line("xcopy src out <nul");
    assert_eq!(host.stdout(), "Overwrite C:\\work\\out\\a.txt (Yes/No/All)? ");
    host.0.borrow_mut().stdout.clear();
    cmd.run_line("echo a| xcopy src out");
    assert_eq!(
        host.stdout(),
        "Overwrite C:\\work\\out\\a.txt (Yes/No/All)? a\nsrc\\a.txt\nsrc\\b.txt\n2 File(s) copied\n"
    );
    host.0.borrow_mut().stdout.clear();
    cmd.run_line("xcopy src out /u /p /l /f <nul");
    assert_eq!(
        host.stdout(),
        "C:\\work\\src\\a.txt -> C:\\work\\out\\a.txt (Y/N)? \
         C:\\work\\src\\b.txt -> C:\\work\\out\\b.txt (Y/N)? 0 File(s)\n"
    );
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
        ProcessInfo { name: "notepad".into(), pid: 41, memory_kib: 1, parent: 1, ..ProcessInfo::default() },
        ProcessInfo { name: "child".into(), pid: 42, memory_kib: 1, parent: 41, ..ProcessInfo::default() },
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

// ------------------------------------------------------------------ DEL /P (spec §6)

#[test]
fn del_p_asks_for_each_file() {
    for (answer, kept) in [("n", true), ("y", false)] {
        let host = given();
        host.file("C:\\work\\a.txt", "x");
        interpreter(&host, Options::default()).run_line(&format!("echo {answer}| del /p a.txt"));
        assert_eq!(host.stdout(), format!("C:\\work\\a.txt, Delete (Y/N)? {answer}\n"));
        assert_eq!(host.metadata("C:\\work\\a.txt").is_some(), kept, "{answer}");
    }
}

// ------------------------------------------------------------------ DIR (spec §6)

/// `C:\\work\\pdir` with a.log (10 bytes), b.txt (30), c.txt (20) and the folder zdir, on a
/// volume with 1,234,567 bytes free.
fn listing() -> FakeHost {
    let host = given();
    host.dir("C:\\work\\pdir").dir("C:\\work\\pdir\\zdir");
    host.file("C:\\work\\pdir\\a.log", &"x".repeat(10));
    host.file("C:\\work\\pdir\\b.txt", &"x".repeat(30));
    host.file("C:\\work\\pdir\\c.txt", &"x".repeat(20));
    host.0.borrow_mut().volume =
        Some(VolumeInfo { label: Some("Temp".into()), serial: 0xC4A4_A989, free: 1_234_567, ..Default::default() });
    host
}

#[test]
fn dir_w_lays_names_out_in_columns_and_ends_with_free_space() {
    let host = listing();
    let mut i = interpreter(&host, Options::default());
    i.run_line("cd pdir");
    i.run_line("dir /w");
    assert_eq!(
        host.stdout(),
        " Volume in drive C is Temp\n Volume Serial Number is C4A4-A989\n\n Directory of C:\\work\\pdir\n\n\
         [.]     [..]    a.log   b.txt   c.txt   [zdir]  \n\
         \x20              3 File(s)             60 bytes\n\
         \x20              3 Dir(s)       1,234,567 bytes free\n"
    );
}

#[test]
fn dircmd_supplies_switches_and_o_keys_add_up() {
    let host = listing();
    let mut i = interpreter(&host, Options::default());
    i.run_line("cd pdir");
    i.run_line("set DIRCMD=/b /o-n");
    i.run_line("dir");
    i.run_line("dir /-b /on /w");
    let out = host.stdout();
    assert!(out.starts_with("zdir\nc.txt\nb.txt\na.log\n"), "{out}");
    assert!(out.contains("[zdir]  c.txt   b.txt   a.log   [..]    [.]     \n"), "{out}");
}

#[test]
fn dir_o_breaks_ties_as_cmd_exe_does() {
    let host = listing();
    let mut i = interpreter(&host, Options::default());
    i.run_line("dir /b /oe pdir");
    assert_eq!(host.stdout(), "zdir\na.log\nc.txt\nb.txt\n");
}

#[test]
fn dir_p_pauses_after_a_screenful_on_the_console() {
    let host = listing();
    host.0.borrow_mut().console = Some((80, 5));
    host.0.borrow_mut().keys = vec![Key::Pressed(' '), Key::Pressed(' '), Key::Pressed(' ')];
    let mut i = interpreter(&host, Options::default());
    i.run_line("dir /b /p pdir");
    assert_eq!(host.stdout(), "a.log\nb.txt\nc.txt\nzdir\n");
    i.run_line("dir /p pdir >nul");
    host.0.borrow_mut().stdout.clear();
    i.run_line("dir /w /p pdir");
    let out = host.stdout();
    assert_eq!(out.matches("Press any key to continue . . . \n").count(), 1, "{out}");
}

// ------------------------------------------------------------------ DATE and TIME (spec §6)

#[test]
fn setting_the_clock_needs_the_privilege() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    assert_eq!(i.run_line("date 12-24-2026"), 1);
    assert_eq!(host.stderr(), "A required privilege is not held by the client.\n");
    host.0.borrow_mut().may_set_clock = true;
    assert_eq!(i.run_line("time 10:30"), 0);
    assert_eq!(i.run_line("date 12/24/26"), 0);
    let w = host.0.borrow();
    assert_eq!((w.clock_set[0].hour, w.clock_set[0].minute, w.clock_set[0].second), (10, 30, 0));
    assert_eq!((w.clock_set[1].year, w.clock_set[1].month, w.clock_set[1].day), (2026, 12, 24));
}

#[test]
fn a_refused_date_is_asked_for_again() {
    let host = given();
    host.0.borrow_mut().may_set_clock = true;
    let mut i = interpreter(&host, Options::default());
    i.run_line("(echo 99-99-99& echo 01-02-2027)| date");
    assert_eq!(
        host.stdout(),
        "The current date is: Sun 12/06/2026 \nEnter the new date: (mm-dd-yy) \n\
         The system cannot accept the date entered.\nEnter the new date: (mm-dd-yy) \n"
    );
    assert_eq!(host.0.borrow().clock_set[0].month, 1);
}

#[test]
fn one_date_format_setting_for_everything() {
    let host = given();
    let env = Environment::from_pairs([("CMD_DATE_FORMAT", "dd.MM.yyyy"), ("CMD_TIME_FORMAT", "HH:mm:ss")]);
    let mut i = Interpreter::new(host.clone(), env, "C:\\work", Options { echo: false, ..Options::default() });
    i.run_line("echo %DATE% %TIME%");
    i.run_line("date /t");
    i.run_line("echo.|date");
    assert_eq!(
        host.stdout(),
        "06.12.2026 09:05:07\n06.12.2026 \nThe current date is: 06.12.2026 \nEnter the new date: (dd-mm-yy) \n"
    );
}

#[test]
fn command_uses_ms_dos_texts_for_date_and_time() {
    let host = given();
    let dos = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    let mut i = interpreter(&host, dos);
    i.run_line("ECHO.|DATE");
    i.run_line("ECHO.|TIME");
    i.run_line("DATE 99-99-99 <NUL");
    assert_eq!(
        host.stdout(),
        "Current date is Sun 12-06-2026\nEnter new date (mm-dd-yy): \n\
         Current time is 9:05:07.42a\nEnter new time: \n\
         Invalid date\nEnter new date (mm-dd-yy): "
    );
}

fn append_world() -> (FakeHost, Interpreter<FakeHost>) {
    let host = given();
    host.dir("C:\\work\\sub").file("C:\\work\\sub\\DATA.TXT", "hello\n");
    let dos = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    let i = interpreter(&host, dos);
    (host, i)
}

#[test]
fn append_lets_readers_find_data_files() {
    let (host, mut i) = append_world();
    i.run_line("APPEND SUB");
    i.run_line("TYPE DATA.TXT");
    i.run_line("FIND \"ell\" DATA.TXT");
    i.run_line("SORT <DATA.TXT");
    assert_eq!(host.stdout(), "hello\n\n---------- DATA.TXT\nhello\nhello\n");
}

#[test]
fn append_reaches_copy_and_fc_only_with_x_on() {
    let (host, mut i) = append_world();
    i.run_line("APPEND SUB");
    i.run_line("COPY DATA.TXT COPIED.TXT >NUL");
    i.run_line("FC DATA.TXT SUB\\DATA.TXT");
    assert!(!host.0.borrow().files.contains_key("C:\\WORK\\COPIED.TXT"));
    assert_eq!(host.stdout(), "File(s) not found : DATA.TXT\n");
    i.run_line("APPEND /X:ON");
    i.run_line("COPY DATA.TXT COPIED.TXT >NUL");
    assert!(host.0.borrow().files.contains_key("C:\\WORK\\COPIED.TXT"));
}

#[test]
fn append_does_not_retry_a_missing_folder() {
    let (host, mut i) = append_world();
    i.run_line("APPEND SUB");
    i.run_line("TYPE NOSUCH\\DATA.TXT");
    assert_eq!(host.stdout(), "");
    assert_eq!(host.stderr(), "Path not found - NOSUCH\\DATA.TXT\n");
}

#[test]
fn append_cleared_or_not_loaded_finds_nothing() {
    let (host, mut i) = append_world();
    i.run_line("TYPE DATA.TXT");
    i.run_line("APPEND SUB");
    i.run_line("APPEND ;");
    i.run_line("TYPE DATA.TXT");
    assert!(!host.stdout().contains("hello"), "{}", host.stdout());
}

#[test]
fn append_never_redirects_writes() {
    let (host, mut i) = append_world();
    i.run_line("APPEND SUB");
    i.run_line("ECHO x>DATA.TXT");
    let w = host.0.borrow();
    assert_eq!(w.files["C:\\WORK\\DATA.TXT"].1.as_deref(), Some(&b"x\n"[..]));
    assert_eq!(w.files["C:\\WORK\\SUB\\DATA.TXT"].1.as_deref(), Some(&b"hello\n"[..]));
}

#[test]
fn append_path_off_leaves_names_with_a_folder_alone() {
    let (host, mut i) = append_world();
    host.dir("C:\\work\\X");
    i.run_line("APPEND SUB /PATH:OFF");
    i.run_line("TYPE X\\DATA.TXT");
    i.run_line("APPEND /PATH:ON");
    i.run_line("TYPE X\\DATA.TXT");
    i.run_line("APPEND");
    assert_eq!(host.stdout(), "hello\nAPPEND=SUB\n");
}

#[test]
fn append_x_on_finds_programs_before_path() {
    let (host, mut i) = append_world();
    host.file("C:\\work\\sub\\HELLO.BAT", "@echo hi from sub\n");
    host.file("C:\\tools\\HELLO.BAT", "@echo hi from tools\n");
    i.run_line("APPEND SUB");
    i.run_line("HELLO");
    i.run_line("APPEND /X:ON");
    i.run_line("HELLO");
    assert_eq!(host.stdout(), "hi from tools\nhi from sub\n");
}

#[test]
fn mode_con_reports_the_code_page_chcp_selected() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("chcp 850 >nul");
    i.run_line("mode con | find \"Code page\"");
    i.run_line("chcp 65001 >nul");
    i.run_line("mode con | find \"Code page\"");
    assert_eq!(host.stdout(), "    Code page:      850\n    Code page:      65001\n");
}

#[test]
fn command_com_has_no_dynamic_variables() {
    let host = given();
    let dos = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    host.file("C:\\tools\\dyn.bat", "@echo off\necho [%errorlevel%] [%cd%] [%random%]\n");
    interpreter(&host, dos).run_batch("C:\\tools\\dyn.bat", "dyn", "");
    assert_eq!(host.stdout(), "[] [] []\n");
}

#[test]
fn command_dir_and_vol_speak_ms_dos() {
    let host = given();
    host.dir("C:\\work\\p").file("C:\\work\\p\\A.TXT", "");
    host.0.borrow_mut().volume = Some(VolumeInfo {
        label: Some("MS-DOS_6".into()),
        serial: 0x375a_8091,
        free: 2_133_852_160,
        ..Default::default()
    });
    let dos = Options { dialect: Dialect::Command, extensions: false, ..Options::default() };
    let mut i = interpreter(&host, dos);
    i.run_line("vol");
    i.run_line("dir nosuch\\x.txt");
    i.run_line("dir p\\nosuch.txt");
    // DIR /B says nothing when nothing matches.
    i.run_line("dir /b p\\nosuch.txt");
    i.run_line("dir /x");
    i.run_line("dir /oq");
    // As MS-DOS 6.22 printed them in QEMU (the messages from its text screen).
    let heading = "\n Volume in drive C is MS-DOS_6   \n Volume Serial Number is 375A-8091\n";
    assert_eq!(host.stdout(), format!("{heading}{heading}{heading} Directory of C:\\WORK\\P\n\n"));
    assert_eq!(
        host.stderr(),
        "Path not found\nFile not found\nInvalid switch -  /x\nParameter format not correct - Q\n"
    );
}

#[test]
fn con_is_the_terminal_even_while_stdout_is_redirected() {
    let host = given();
    host.0.borrow_mut().terminal = true;
    let mut i = interpreter(&host, Options::default());
    i.run_line("echo to-con>con");
    i.run_line("echo to-stdout");
    assert_eq!(host.stdout(), "to-stdout\n");
    assert_eq!(host.0.borrow().files["TERMINAL"].1.as_deref(), Some(&b"to-con\n"[..]));
}

#[test]
fn con_without_a_terminal_is_stdout() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("echo x>con");
    assert_eq!(host.stdout(), "x\n");
}

#[test]
fn con_gets_unicode_whatever_code_page_chcp_selected() {
    let host = given();
    host.0.borrow_mut().terminal = true;
    host.file("C:\\work\\out.txt", "");
    let mut i = interpreter(&host, Options::default());
    i.run_line("chcp 850 >nul");
    i.run_line("echo Größe>con");
    i.run_line("echo Größe>out.txt");
    let w = host.0.borrow();
    assert_eq!(w.files["TERMINAL"].1.as_deref(), Some("Größe\n".as_bytes()));
    // A file still gets the code page: ö and ß are 0x94 and 0xE1 in 850.
    assert_eq!(w.files["C:\\WORK\\OUT.TXT"].1.as_deref(), Some(&b"Gr\x94\xe1e\n"[..]));
}

#[test]
fn mountvol_gives_the_system_partition_a_free_letter() {
    let host = given();
    host.0.borrow_mut().letters = vec!['C'];
    let mut i = interpreter(&host, Options::default());
    i.run_line("mountvol S: /s");
    assert_eq!((host.stderr(), i.errorlevel), ("The system cannot find the file specified.\n".into(), 1));
    host.0.borrow_mut().system_partition = Some(Vec::new());
    i.run_line("mountvol C: /s");
    assert!(host.stderr().ends_with("The directory is not empty.\n"));
    i.run_line("mountvol S: /S");
    assert_eq!((host.stdout(), i.errorlevel), (String::new(), 0));
    assert_eq!(host.0.borrow().system_partition, Some(vec!['S']));
}

#[test]
fn mountvol_keeps_automounting_off_in_the_registry() {
    let host = given();
    let mut i = interpreter(&host, Options::default());
    i.run_line("mountvol /n");
    assert!(host.0.borrow().registry.as_deref().unwrap().contains("\"NoAutoMount\"=dword:00000001"));
    i.run_line("mountvol /E");
    assert!(host.0.borrow().registry.as_deref().unwrap().contains("\"NoAutoMount\"=dword:00000000"));
    i.run_line("mountvol /r");
    assert_eq!((host.stdout(), host.stderr()), (String::new(), String::new()));
    assert_eq!((host.0.borrow().automount.clone(), host.0.borrow().stale_removed), (vec![false, true], 1));
    i.run_line("mountvol /r extra");
    assert_eq!((host.stderr(), i.errorlevel), ("The parameter is incorrect.\n".into(), 1));
    i.run_line("mountvol /bogus");
    assert!(host.stdout().starts_with("Creates, deletes, or lists a volume mount point.\n"));
    assert_eq!(i.errorlevel, 0);
}

/// What `line` prints for this user on the computer `BOX`, and its ERRORLEVEL.
fn as_user(uid: u32, name: &str, line: &str) -> (String, i32) {
    let host = given();
    let groups = vec![(uid, name.to_string())];
    host.0.borrow_mut().identity = Some(Identity { uid, user: name.into(), groups, session: 42 });
    let env = Environment::from_pairs([("COMPUTERNAME", "BOX"), ("USERNAME", name)]);
    let mut i = Interpreter::new(host.clone(), env, "C:\\work", Options { echo: false, ..Options::default() });
    i.run_line(line);
    (host.stdout() + &host.stderr(), i.errorlevel)
}

#[test]
fn whoami_groups_tells_an_elevated_user_by_the_high_level() {
    let test = "whoami /groups | find \"S-1-16-12288\" >nul";
    assert_eq!(as_user(0, "root", test).1, 0);
    assert_eq!(as_user(1000, "alice", test).1, 1);
    assert!(as_user(1000, "alice", "whoami /groups").0.contains("S-1-16-8192"));
}

#[test]
fn whoami_shows_the_unix_sids() {
    let alice = |line: &str| as_user(1000, "alice", line);
    assert_eq!(alice("whoami"), ("box\\alice\n".into(), 0));
    assert_eq!(
        alice("whoami /user").0,
        "\nUSER INFORMATION\n----------------\n\nUser Name SID          \n========= =============\n\
         box\\alice S-1-22-1-1000\n"
    );
    assert_eq!(alice("whoami /user /fo csv /nh").0, "\"box\\alice\",\"S-1-22-1-1000\"\n");
    assert_eq!(alice("whoami /logonid").0, "S-1-5-5-0-42\n");
    // One empty line parts the blocks, and /ALL ends with one.
    assert_eq!(alice("whoami /user /priv /nh").0.matches("\n\n").count(), 1);
    assert!(alice("whoami /all /nh").0.ends_with("Enabled\n\n"));
}

#[test]
fn whoami_refuses_what_a_unix_account_cannot_have() {
    let (text, code) = as_user(1000, "alice", "whoami /upn");
    assert!(text.starts_with("ERROR: Unable to get User Principal Name (UPN) as the current logged-on user\n"));
    assert_eq!(code, 1);
    assert_eq!(
        as_user(1000, "alice", "whoami /bogus"),
        ("ERROR: Invalid argument/option - '/bogus'.\nType \"WHOAMI /?\" for usage.\n".into(), 1)
    );
}
