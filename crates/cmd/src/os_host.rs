//! The [`Host`] of a real operating system.

use std::any::Any;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, Timelike};
use cmd_core::host::*;

use crate::drives::DriveMap;

/// A file opened for writing.
struct OsFile(File);

impl Write for OsFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl HostFile for OsFile {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The terminal opened for `>con`. It gets text as the console does: UTF-8 on Unix; on Windows
/// UTF-16 through `WriteConsoleW`, as Rust's own stdout writes, so the console's code page plays
/// no part. A UTF-8 sequence split across two writes waits in `pending` for its rest.
struct Terminal {
    file: File,
    #[cfg_attr(not(windows), allow(dead_code))] // Only Windows decodes the text it writes.
    pending: Vec<u8>,
}

impl Write for Terminal {
    #[cfg(not(windows))]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }
    #[cfg(windows)]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        let (text, rest) = match std::str::from_utf8(&self.pending) {
            Ok(text) => (text.to_string(), Vec::new()),
            // An incomplete sequence at the end waits; anything else invalid is replaced.
            Err(e) if e.error_len().is_none() => {
                let (done, rest) = self.pending.split_at(e.valid_up_to());
                (String::from_utf8_lossy(done).into_owned(), rest.to_vec())
            }
            Err(_) => (String::from_utf8_lossy(&self.pending).into_owned(), Vec::new()),
        };
        self.pending = rest;
        write_console(&self.file, &text)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl HostFile for Terminal {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_terminal(&self) -> bool {
        true
    }
}

/// Writes `text` to a console handle in UTF-16.
#[cfg(windows)]
fn write_console(console: &File, text: &str) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn WriteConsoleW(
            console: *mut std::ffi::c_void,
            buffer: *const u16,
            length: u32,
            written: *mut u32,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut start = 0;
    while start < wide.len() {
        let chunk = &wide[start..wide.len().min(start + 8192)];
        let mut written = 0u32;
        // SAFETY: the handle is the open CONOUT$ file, the buffer holds `chunk.len()` UTF-16 units
        // and outlives the call, `written` is a valid out-parameter and the reserved one is null.
        let ok = unsafe {
            WriteConsoleW(
                console.as_raw_handle(),
                chunk.as_ptr(),
                chunk.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        start += written as usize;
    }
    Ok(())
}

/// The reading end of a pipe.
struct OsStream(BufReader<File>);

impl Read for OsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl BufRead for OsStream {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.0.fill_buf()
    }
    fn consume(&mut self, amount: usize) {
        self.0.consume(amount)
    }
}

impl HostStream for OsStream {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An in-memory buffer a child writes into, and the thread draining the pipe into it.
type BufferReader = (Rc<std::cell::RefCell<Vec<u8>>>, std::thread::JoinHandle<Vec<u8>>);

/// A started program and the threads draining its output into in-memory buffers.
struct Running {
    child: std::process::Child,
    readers: Vec<BufferReader>,
}

/// The host of the running process.
pub struct OsHost {
    pub drives: DriveMap,
    rng: u64,
    children: HashMap<ChildId, Running>,
    next_child: ChildId,
    /// A write to this process's standard output found its reader gone.
    stdout_broken: bool,
    /// The medium `FORMAT` is working on.
    formatting: Option<crate::formatting::Target>,
    /// The system pings `PING` runs.
    #[cfg(unix)]
    pings: crate::ping::Pings,
    /// The interactive prompt's line editor and history.
    #[cfg(unix)]
    editor: crate::lineedit::Editor,
}

impl OsHost {
    /// Gives a device a letter, mounting it when it is not mounted yet. It gets none when it cannot
    /// be mounted.
    fn assign_device(&mut self, drive: char, device: PathBuf, root: Option<PathBuf>) -> io::Result<()> {
        let root = root.or_else(|| self.drives.mount_device(&device)).ok_or(io::ErrorKind::PermissionDenied)?;
        self.drives.assign(drive, Some(device), Some(root));
        match self.drives.state(drive) {
            DriveState::Ready => Ok(()),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    pub fn new(drives: DriveMap) -> Self {
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        Self {
            drives,
            rng: seed | 1,
            children: HashMap::new(),
            next_child: 1,
            stdout_broken: false,
            formatting: None,
            #[cfg(unix)]
            pings: Default::default(),
            #[cfg(unix)]
            editor: Default::default(),
        }
    }

    #[cfg(unix)]
    /// The names a word at the prompt can become: entries of its folder (relative to `cwd`) whose
    /// names start with its last part, case-insensitively, in name order, with the folder part kept.
    fn completions(&self, cwd: &str, word: &str) -> Vec<String> {
        let cut = word.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
        let (dir, prefix) = word.split_at(cut);
        let folder =
            if dir.is_empty() { cwd.to_string() } else { cmd_core::winpath::absolutize(cwd, |_| cwd.to_string(), dir) };
        let Ok(host) = self.host_path(&folder) else { return Vec::new() };
        let Ok(entries) = fs::read_dir(host) else { return Vec::new() };
        let lower = prefix.to_lowercase();
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_lowercase().starts_with(&lower))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.into_iter().map(|n| format!("{dir}{n}")).collect()
    }

    fn host_path(&self, win: &str) -> io::Result<PathBuf> {
        self.ready_path(win).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "unmapped drive"))
    }

    /// The host path of a Windows path, mounting the drive's medium first when it is not ready.
    fn ready_path(&self, win: &str) -> Option<PathBuf> {
        self.drives.resolve(win).or_else(|| {
            let drive = cmd_core::winpath::split_drive(win).0?;
            (self.drives.state(drive) == DriveState::Ready).then(|| self.drives.resolve(win)).flatten()
        })
    }

    /// The mount entry and device of a drive's root.
    fn mount_entry(&self, drive: char) -> Option<(crate::media::MountEntry, PathBuf)> {
        let root = self.drives.root(drive)?;
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let entry = crate::volumes::mount_of(&root, &crate::media::mounts())?;
        let device = crate::volumes::device_of(&entry)?;
        Some((entry, device))
    }

    #[cfg(not(windows))]
    /// Turns a Windows-path argument into a host path where that is unambiguous: an absolute path
    /// on a mapped drive always, a relative one with backslashes when it names something that exists.
    fn translate_arg(&self, arg: &str, cwd: &Path) -> String {
        if self.drives.is_mapped_absolute(arg) {
            if let Some(p) = self.drives.resolve(arg) {
                let mut s = p.to_string_lossy().into_owned();
                if arg.ends_with(['\\', '/']) && !s.ends_with('/') {
                    s.push('/');
                }
                return s;
            }
        }
        if arg.contains('\\') && !arg.starts_with('\\') {
            let candidate = arg.replace('\\', "/");
            let full = cwd.join(&candidate);
            if full.exists() || full.parent().is_some_and(|p| p != cwd && p.is_dir()) {
                return candidate;
            }
        }
        arg.to_string()
    }

    fn stdin_for(&self, source: &Source) -> io::Result<(Stdio, Option<Vec<u8>>)> {
        Ok(match source {
            Source::Console => (Stdio::inherit(), None),
            Source::Null => (Stdio::null(), None),
            Source::File(p) => (Stdio::from(File::open(self.host_path(p)?)?), None),
            Source::Bytes(cursor) => {
                let c = cursor.borrow();
                let pos = (c.position() as usize).min(c.get_ref().len());
                (Stdio::piped(), Some(c.get_ref()[pos..].to_vec()))
            }
            // The child reads the pipe itself. Whatever this process already buffered from it is
            // not handed on; a program reading a pipe is normally its only reader.
            Source::Stream(stream) => {
                let s = stream.borrow();
                let os = s.as_any().downcast_ref::<OsStream>().ok_or_else(|| io::Error::other("foreign stream"))?;
                (Stdio::from(os.0.get_ref().try_clone()?), None)
            }
        })
    }

    /// Turns a link target as written into what the link should store: an absolute path on a
    /// mapped drive becomes the host path, a relative one keeps its form with `/` separators.
    fn link_target(&self, target: &str) -> io::Result<PathBuf> {
        if cmd_core::winpath::split_drive(target).0.is_some() {
            return self.host_path(target);
        }
        Ok(PathBuf::from(if cfg!(windows) { target.to_string() } else { target.replace('\\', "/") }))
    }
}

fn local_time(t: chrono::DateTime<Local>) -> LocalTime {
    LocalTime {
        year: t.year(),
        month: t.month(),
        day: t.day(),
        hour: t.hour(),
        minute: t.minute(),
        second: t.second(),
        centisecond: t.nanosecond() / 10_000_000 % 100,
        weekday: t.weekday().num_days_from_sunday(),
    }
}

fn info(path: &Path, meta: &fs::Metadata) -> FileInfo {
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (hidden, system, archive) = crate::dosattrib::read(path, meta.is_dir());
    FileInfo {
        is_dir: meta.is_dir(),
        // A folder has no size on Windows; Unix file systems report their own (ext4: 4096).
        size: if meta.is_dir() { 0 } else { meta.len() },
        readonly: meta.permissions().readonly(),
        hidden: hidden && name != "." && name != "..",
        system,
        archive,
        executable,
        modified: meta.modified().ok().map(|m| local_time(m.into())),
        modified_nanos: meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.subsec_nanos()),
    }
}

impl Host for OsHost {
    fn console_write(&mut self, err: bool, data: &[u8]) {
        if err {
            let mut e = io::stderr().lock();
            let _ = e.write_all(data);
            let _ = e.flush();
        } else {
            let mut o = io::stdout().lock();
            if let Err(e) = o.write_all(data).and_then(|()| o.flush()) {
                self.stdout_broken |= e.kind() == io::ErrorKind::BrokenPipe;
            }
        }
    }

    fn console_output_closed(&self) -> bool {
        self.stdout_broken
    }

    fn console_read_line(&mut self) -> Option<String> {
        let mut line = String::new();
        match io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }
    }

    fn console_edit_line(&mut self, cwd: &str) -> Option<String> {
        #[cfg(unix)]
        if io::stdin().is_terminal() && io::stdout().is_terminal() {
            let mut editor = std::mem::take(&mut self.editor);
            let line = crate::lineedit::read_line(&mut editor, &|word| self.completions(cwd, word));
            self.editor = editor;
            return line;
        }
        let _ = cwd;
        self.console_read_line()
    }

    #[cfg(unix)]
    fn console_history(&self) -> Vec<String> {
        self.editor.history.clone()
    }

    fn console_clear(&mut self) {
        if io::stdout().is_terminal() {
            self.console_write(false, b"\x1b[2J\x1b[H");
        } else {
            // cmd.exe's CLS writes a form feed when its output is not a console.
            self.console_write(false, b"\x0c");
        }
    }

    fn console_title(&mut self, title: &str) {
        if io::stdout().is_terminal() {
            self.console_write(false, format!("\x1b]0;{title}\x07").as_bytes());
        }
    }

    fn is_interactive(&self) -> bool {
        io::stdin().is_terminal()
    }

    fn metadata(&self, path: &str) -> Option<FileInfo> {
        let p = self.ready_path(path)?;
        fs::metadata(&p).ok().map(|m| info(&p, &m))
    }

    fn canonicalize(&self, path: &str) -> Option<String> {
        let p = self.drives.resolve(path)?;
        p.symlink_metadata().ok()?;
        Some(self.drives.to_windows(&p))
    }

    fn read_dir(&self, path: &str) -> io::Result<Vec<DirEntry>> {
        let p = self.host_path(path)?;
        let mut out = Vec::new();
        for entry in fs::read_dir(&p)? {
            let entry = entry?;
            let full = entry.path();
            if let Ok(meta) = fs::metadata(&full) {
                out.push(DirEntry { name: entry.file_name().to_string_lossy().into_owned(), info: info(&full, &meta) });
            }
        }
        Ok(out)
    }

    fn read_file(&self, path: &str) -> io::Result<Vec<u8>> {
        fs::read(self.host_path(path)?)
    }

    fn create_file(&mut self, path: &str, append: bool) -> io::Result<Box<dyn HostFile>> {
        let p = self.host_path(path)?;
        let f = OpenOptions::new().write(true).create(true).append(append).truncate(!append).open(p)?;
        Ok(Box::new(OsFile(f)))
    }

    fn open_terminal(&mut self) -> Option<Box<dyn HostFile>> {
        let name = if cfg!(windows) { "CONOUT$" } else { "/dev/tty" };
        let file = OpenOptions::new().write(true).open(name).ok()?;
        Some(Box::new(Terminal { file, pending: Vec::new() }))
    }

    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        fs::remove_file(self.host_path(path)?)
    }

    fn create_dir(&mut self, path: &str) -> io::Result<()> {
        fs::create_dir(self.host_path(path)?)
    }

    fn remove_dir(&mut self, path: &str) -> io::Result<()> {
        fs::remove_dir(self.host_path(path)?)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.host_path(from)?, self.host_path(to)?)
    }

    fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        // As on Windows, a copy keeps the modification time of its source.
        let (from, to) = (self.host_path(from)?, self.host_path(to)?);
        fs::copy(&from, &to)?;
        if let Ok(modified) = fs::metadata(&from).and_then(|m| m.modified()) {
            let _ = File::options().write(true).open(&to).and_then(|f| f.set_modified(modified));
        }
        Ok(())
    }

    fn spawn(&mut self, request: SpawnRequest) -> io::Result<i32> {
        let wait = request.wait;
        let running = self.start(request)?;
        if !wait {
            return Ok(0);
        }
        self.finish(running)
    }

    fn pipe(&mut self) -> Option<(Source, Sink)> {
        let (reader, writer) = io::pipe().ok()?;
        let reader = OsStream(BufReader::new(pipe_file(reader)));
        let writer = OsFile(pipe_file(writer));
        Some((
            Source::Stream(Rc::new(std::cell::RefCell::new(Box::new(reader)))),
            Sink::File(Rc::new(std::cell::RefCell::new(Box::new(writer)))),
        ))
    }

    fn this_interpreter(&self) -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        // Windows' canonical form is a `\\?\` path, which nothing downstream expects.
        let exe = if cfg!(windows) { exe } else { fs::canonicalize(&exe).unwrap_or(exe) };
        Some(self.drives.to_windows(&exe))
    }

    fn spawn_background(&mut self, request: SpawnRequest) -> io::Result<ChildId> {
        let running = self.start(request)?;
        let id = self.next_child;
        self.next_child += 1;
        self.children.insert(id, running);
        Ok(id)
    }

    fn wait_child(&mut self, child: ChildId) -> i32 {
        match self.children.remove(&child) {
            Some(running) => self.finish(running).unwrap_or(1),
            None => 0,
        }
    }

    fn create_link(&mut self, link: &str, target: &str, kind: LinkKind) -> io::Result<()> {
        let link = self.host_path(link)?;
        let target = self.link_target(target)?;
        match kind {
            LinkKind::Hard => fs::hard_link(target, link),
            #[cfg(unix)]
            _ => std::os::unix::fs::symlink(target, link),
            #[cfg(windows)]
            LinkKind::File => std::os::windows::fs::symlink_file(target, link),
            #[cfg(windows)]
            LinkKind::Directory | LinkKind::Junction => std::os::windows::fs::symlink_dir(target, link),
        }
    }

    fn processes(&mut self) -> Vec<ProcessInfo> {
        crate::processes::list()
    }

    fn process_modules(&mut self, pid: u32) -> Vec<String> {
        crate::processes::modules(pid)
    }

    fn take_interrupt(&mut self) -> bool {
        crate::interrupt::take()
    }

    fn console_read_key(&mut self, timeout_ms: Option<u64>) -> Key {
        crate::keys::read_key(timeout_ms)
    }

    fn sleep(&mut self, milliseconds: u64) {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds));
    }

    fn now(&self) -> LocalTime {
        local_time(Local::now())
    }

    fn set_clock(&mut self, t: LocalTime) -> io::Result<()> {
        use chrono::TimeZone;
        let when = Local
            .with_ymd_and_hms(t.year, t.month, t.day, t.hour, t.minute, t.second)
            .earliest()
            .ok_or(io::ErrorKind::InvalidInput)?;
        #[cfg(unix)]
        {
            let spec =
                libc::timespec { tv_sec: when.timestamp() as libc::time_t, tv_nsec: (t.centisecond * 10_000_000) as _ };
            // SAFETY: clock_settime reads a timespec the call owns.
            if unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &spec) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let _ = when;
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }

    fn random(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 16) as u32
    }

    fn console_size(&self) -> Option<(u16, u16)> {
        crate::console::size()
    }

    fn console_resize(&mut self, columns: u16, lines: u16) -> bool {
        crate::console::resize(columns, lines)
    }

    fn set_clipboard(&mut self, text: &str) -> bool {
        crate::console::set_clipboard(text)
    }

    fn registry_load(&self) -> Option<String> {
        fs::read_to_string(registry_file()?).ok()
    }

    fn registry_save(&mut self, text: &str) -> io::Result<()> {
        let file = registry_file().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(file, text)
    }

    fn os_version(&self) -> cmd_core::host::OsVersion {
        crate::os_version::current()
    }

    fn set_attributes(&mut self, path: &str, attributes: Attributes) -> io::Result<()> {
        crate::dosattrib::write(&self.host_path(path)?, &attributes)
    }

    fn memory(&self) -> Option<MemoryInfo> {
        crate::sysinfo::memory()
    }

    #[cfg(unix)]
    fn identity(&self) -> Option<cmd_core::host::Identity> {
        Some(crate::identity::current())
    }

    fn network(&self) -> Option<NetworkInfo> {
        crate::sysinfo::network()
    }

    fn connections(&self) -> Vec<Connection> {
        crate::sysinfo::connections()
    }

    fn routes(&self) -> Vec<Route> {
        crate::sysinfo::routes()
    }

    #[cfg(unix)]
    fn network_action(&mut self, action: &NetworkAction) -> io::Result<()> {
        crate::netaction::perform(action)
    }

    #[cfg(unix)]
    fn dns_cache(&self) -> Option<Vec<CachedRecord>> {
        crate::netaction::dns_cache()
    }

    fn download(&mut self, url: &str) -> Result<Vec<u8>, cmd_core::host::DownloadError> {
        crate::download::fetch(url)
    }

    fn interface_counters(&self) -> Vec<InterfaceCounters> {
        crate::sysinfo::interface_counters()
    }

    fn protocol_counters(&self) -> Vec<(String, i64)> {
        crate::sysinfo::protocol_counters()
    }

    fn udp_exchange(&mut self, server: std::net::SocketAddr, request: &[u8], timeout_ms: u64) -> io::Result<Vec<u8>> {
        let local = if server.is_ipv6() {
            std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0))
        } else {
            std::net::SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, 0))
        };
        let socket = std::net::UdpSocket::bind(local)?;
        socket.set_read_timeout(Some(std::time::Duration::from_millis(timeout_ms.max(1))))?;
        socket.send_to(request, server)?;
        let mut buffer = vec![0u8; 4096];
        loop {
            let (n, from) = socket.recv_from(&mut buffer)?;
            if from.ip() == server.ip() {
                buffer.truncate(n);
                return Ok(buffer);
            }
        }
    }

    #[cfg(unix)]
    fn ping_start(&mut self, request: &PingRequest) -> io::Result<PingId> {
        self.pings.start(request)
    }

    #[cfg(unix)]
    fn ping_next(&mut self, ping: PingId) -> Option<PingEvent> {
        self.pings.next(ping)
    }

    #[cfg(unix)]
    fn ping_stop(&mut self, ping: PingId) {
        self.pings.stop(ping)
    }

    #[cfg(unix)]
    fn kill(&mut self, pid: u32, force: bool) -> io::Result<()> {
        let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: kill(2) takes plain integers and touches no memory of ours.
        if unsafe { libc::kill(pid as libc::pid_t, signal) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    #[cfg(windows)]
    fn kill(&mut self, pid: u32, force: bool) -> io::Result<()> {
        let mut command = Command::new("taskkill.exe");
        command.args(["/PID", &pid.to_string()]);
        if force {
            command.arg("/F");
        }
        let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
        if status.success() { Ok(()) } else { Err(io::ErrorKind::PermissionDenied.into()) }
    }

    fn file_systems(&self) -> Vec<String> {
        crate::mkfs::names(&crate::mkfs::tools())
    }

    fn format_prepare(&mut self, drive: char, floppy_bytes: Option<u64>) -> io::Result<FormatTarget> {
        let target = crate::formatting::prepare(&self.drives, drive, floppy_bytes)?;
        let result = FormatTarget { size: target.size(), image: target.is_image() };
        self.formatting = Some(target);
        Ok(result)
    }

    fn format_erase(&mut self, _drive: char, offset: u64, len: u64) -> io::Result<()> {
        let target = self.formatting.as_mut().ok_or(io::ErrorKind::InvalidInput)?;
        crate::formatting::erase(target, offset, len)
    }

    fn format_make(&mut self, _drive: char, request: &FormatRequest) -> io::Result<Vec<u8>> {
        let target = self.formatting.as_ref().ok_or(io::ErrorKind::InvalidInput)?;
        crate::formatting::make(target, request)
    }

    fn format_finish(&mut self, _drive: char) {
        if let Some(target) = self.formatting.take() {
            crate::formatting::finish(&self.drives, target);
        }
    }

    fn make_bootable(&mut self, drive: char) -> io::Result<()> {
        crate::formatting::make_bootable(&self.drives, drive)
    }

    fn drive_state(&mut self, drive: char) -> DriveState {
        if cfg!(windows) {
            return match fs::metadata(format!("{drive}:\\")) {
                Ok(m) if m.is_dir() => DriveState::Ready,
                Ok(_) => DriveState::Missing,
                Err(e) if e.raw_os_error() == Some(21) => DriveState::NotReady, // ERROR_NOT_READY
                Err(_) => DriveState::Missing,
            };
        }
        self.drives.state(drive)
    }

    fn drives(&self) -> Vec<DriveInfo> {
        self.drives.list()
    }

    fn substitute(&mut self, drive: char, target: Option<&str>) -> io::Result<()> {
        // Windows resolves drive letters itself: a substitution there is the system's, as
        // `subst.exe` makes it.
        if cfg!(windows) {
            let letter = format!("{drive}:");
            let args: Vec<&str> = match target {
                Some(win) => vec![&letter, win],
                None => vec![&letter, "/D"],
            };
            let status = Command::new("subst").args(&args).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
            return if status.success() { Ok(()) } else { Err(io::ErrorKind::AlreadyExists.into()) };
        }
        match target {
            Some(win) => {
                let dir = self.host_path(win)?;
                if !dir.is_dir() {
                    return Err(io::ErrorKind::NotFound.into());
                }
                if self.drives.substitute(drive, &dir) { Ok(()) } else { Err(io::ErrorKind::AlreadyExists.into()) }
            }
            None if self.drives.unsubstitute(drive) => Ok(()),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn open_document(&mut self, target: &str, cwd: &str) -> io::Result<()> {
        let cwd = self.host_path(cwd)?;
        let is_path =
            cmd_core::winpath::split_drive(target).0.is_some() || cmd_core::winpath::split_unc(target).is_some();
        if is_path {
            let path = self.host_path(target)?;
            if !path.exists() {
                return Err(io::ErrorKind::NotFound.into());
            }
            crate::desktop::open(path.as_os_str(), &cwd)
        } else {
            crate::desktop::open(std::ffi::OsStr::new(target), &cwd)
        }
    }

    fn map_share(&mut self, drive: char, share: Option<&str>) -> io::Result<()> {
        // On Windows `subst` takes a UNC path as it takes a folder.
        if cfg!(windows) {
            return self.substitute(drive, share);
        }
        match share {
            Some(unc) => {
                let dir = self.drives.resolve(unc).filter(|d| d.is_dir()).ok_or(io::ErrorKind::NotFound)?;
                if self.drives.substitute(drive, &dir) { Ok(()) } else { Err(io::ErrorKind::AlreadyExists.into()) }
            }
            None if self.drives.unsubstitute(drive) => Ok(()),
            None => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn substitutions(&self) -> Vec<(char, String)> {
        // `subst.exe` lists `R:\: => C:\dir`.
        if cfg!(windows) {
            let Ok(out) = Command::new("subst").output() else { return Vec::new() };
            return String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|l| {
                    let (from, to) = l.split_once(" => ")?;
                    Some((from.chars().next()?.to_ascii_uppercase(), to.trim().to_string()))
                })
                .collect();
        }
        let joins = self.drives.substitutions();
        joins.into_iter().map(|(l, p)| (l, self.drives.to_windows(&p))).collect()
    }

    fn join(&mut self, drive: char, dir: Option<&str>) -> io::Result<()> {
        let Some(win) = dir else {
            return if self.drives.unjoin(drive) { Ok(()) } else { Err(io::ErrorKind::NotFound.into()) };
        };
        if self.drives.state(drive) != DriveState::Ready {
            return Err(io::ErrorKind::NotFound.into());
        }
        let root = self.drives.root(drive).ok_or(io::ErrorKind::NotFound)?;
        let target = self.host_path(win)?;
        if target.starts_with(&root)
            || cmd_core::winpath::split_drive(win).0.is_some_and(|d| d.eq_ignore_ascii_case(&drive))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if target.exists() {
            if !target.is_dir() || fs::read_dir(&target)?.next().is_some() {
                return Err(io::ErrorKind::DirectoryNotEmpty.into());
            }
        } else {
            fs::create_dir(&target)?;
        }
        self.drives.join(drive, &target);
        Ok(())
    }

    fn joins(&self) -> Vec<(char, String)> {
        self.drives.joins().into_iter().map(|(l, dir)| (l, self.drives.to_windows(&dir))).collect()
    }

    fn volume(&mut self, drive: char) -> Option<VolumeInfo> {
        if self.drives.state(drive) != DriveState::Ready {
            return None;
        }
        crate::volumes::volume_at(&self.drives.root(drive)?)
    }

    fn set_label(&mut self, drive: char, label: &str) -> io::Result<()> {
        let (entry, device) = self.mount_entry(drive).ok_or(io::ErrorKind::NotFound)?;
        crate::volumes::set_label(&device, &entry.fs_type, label)
    }

    fn volumes(&mut self) -> Vec<Volume> {
        let mut volumes: Vec<(PathBuf, Volume)> = Vec::new();
        for entry in crate::media::mounts() {
            let Some(device) = crate::volumes::device_of(&entry) else { continue };
            let mut point = self.drives.to_windows(&entry.target);
            if !point.ends_with('\\') {
                point.push('\\');
            }
            match volumes.iter_mut().find(|(d, _)| *d == device) {
                Some((_, v)) => v.mount_points.push(point),
                None => {
                    let id = crate::volumes::uuid_of(&device).unwrap_or_else(|| device.to_string_lossy().into_owned());
                    let name = format!("\\\\?\\Volume{{{}}}\\", crate::volumes::guid_of(&id));
                    volumes.push((device, Volume { name, mount_points: vec![point] }));
                }
            }
        }
        for info in self.drives.list() {
            let Some(device) = self.drives.device(info.letter) else { continue };
            let device = std::fs::canonicalize(&device).unwrap_or(device);
            if volumes.iter().any(|(d, _)| *d == device) {
                continue;
            }
            let id = crate::volumes::uuid_of(&device).unwrap_or_else(|| device.to_string_lossy().into_owned());
            let name = format!("\\\\?\\Volume{{{}}}\\", crate::volumes::guid_of(&id));
            volumes.push((device, Volume { name, mount_points: Vec::new() }));
        }
        volumes.into_iter().map(|(_, v)| v).collect()
    }

    fn remove_drive(&mut self, drive: char, unmount: bool) -> io::Result<()> {
        if self.drives.kind(drive).is_none() {
            return Err(io::ErrorKind::NotFound.into());
        }
        if unmount && self.drives.device(drive).is_some() && !self.drives.unmount(drive) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.drives.remove(drive);
        Ok(())
    }

    fn assign_volume(&mut self, drive: char, volume: &str) -> io::Result<()> {
        let wanted = volume.trim_end_matches('\\').to_ascii_lowercase();
        let mut found = None;
        for entry in crate::media::mounts() {
            let Some(device) = crate::volumes::device_of(&entry) else { continue };
            let id = crate::volumes::uuid_of(&device).unwrap_or_else(|| device.to_string_lossy().into_owned());
            if format!("\\\\?\\volume{{{}}}", crate::volumes::guid_of(&id)) == wanted {
                found = Some((device, Some(entry.target)));
                break;
            }
        }
        if found.is_none() {
            for info in self.drives.list() {
                let Some(device) = self.drives.device(info.letter) else { continue };
                let id = crate::volumes::uuid_of(&device).unwrap_or_else(|| device.to_string_lossy().into_owned());
                if format!("\\\\?\\volume{{{}}}", crate::volumes::guid_of(&id)) == wanted {
                    found = Some((device, None));
                    break;
                }
            }
        }
        let (device, root) = found.ok_or(io::ErrorKind::NotFound)?;
        self.assign_device(drive, device, root)
    }

    fn assign_system_partition(&mut self, drive: char) -> io::Result<()> {
        if self.drives.kind(drive).is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let device = self.drives.system_partition().ok_or(io::ErrorKind::NotFound)?;
        self.assign_device(drive, device, None)
    }

    fn remove_stale_drives(&mut self) {
        self.drives.remove_stale();
    }

    fn set_automount(&mut self, on: bool) {
        self.drives.set_automount(on);
    }

    fn newline(&self) -> &'static str {
        if cfg!(windows) { "\r\n" } else { "\n" }
    }
}

/// True when `program` is this very executable.
#[cfg(not(windows))]
fn is_this_interpreter(program: &Path) -> bool {
    let canonical = |p: &Path| fs::canonicalize(p).ok();
    let me = std::env::current_exe().ok().and_then(|p| canonical(&p));
    me.is_some() && canonical(program) == me
}

/// Where the registry is kept: `CMD_REGISTRY`, else `registry.reg` in the user's configuration
/// folder (`$XDG_CONFIG_HOME/cmd`, `~/.config/cmd`; `%APPDATA%\cmd` on Windows).
pub fn registry_file() -> Option<PathBuf> {
    if let Some(file) = std::env::var_os("CMD_REGISTRY") {
        return Some(PathBuf::from(file));
    }
    let config = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    config.map(|c| c.join("cmd").join("registry.reg"))
}

impl OsHost {
    /// Starts a program; [`OsHost::finish`] waits for it.
    fn start(&mut self, request: SpawnRequest) -> io::Result<Running> {
        let program = self.host_path(&request.program)?;
        let cwd = self.host_path(&request.cwd)?;
        let ext = program.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let runner = request.env.iter().find(|(k, _)| k.eq_ignore_ascii_case("CMD_EXE_RUNNER")).map(|(_, v)| v.clone());
        let mut cmd = if !cfg!(windows) && (ext == "exe" || ext == "com") {
            // A Windows program on a non-Windows host: hand it to the configured runner (e.g. wine).
            let Some(runner) = runner else {
                return Err(io::Error::other("is a Windows program; set CMD_EXE_RUNNER (e.g. wine) to run it"));
            };
            let mut c = Command::new(runner);
            c.arg(&program);
            c
        } else {
            Command::new(&program)
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(request.raw_args.trim_start());
        }
        // This interpreter gets its command line as written, as cmd.exe does; other programs get it
        // split, with Windows paths turned into host paths.
        #[cfg(not(windows))]
        if is_this_interpreter(&program) {
            cmd.arg(crate::RAW_ARGS).arg(request.raw_args.trim_start());
        } else {
            // A native program gets its wildcards expanded; a Windows program expands its own.
            let glob = ext != "exe"
                && ext != "com"
                && !request.env.iter().any(|(k, v)| k.eq_ignore_ascii_case("CMD_GLOB") && v.trim() == "0");
            for (i, arg) in request.args.iter().enumerate() {
                let quoted = request.quoted.get(i).copied().unwrap_or(true);
                let names = glob
                    .then(|| crate::glob::expand(arg, quoted, &request.cwd, &cwd, |w| self.drives.resolve(w)))
                    .flatten();
                match names {
                    Some(names) => cmd.args(names),
                    None => cmd.arg(self.translate_arg(arg, &cwd)),
                };
            }
        }
        // START without /B: a window of its own, through a terminal emulator (spec §8).
        #[cfg(not(windows))]
        if let Some(title) = &request.window {
            let var =
                |name: &str| request.env.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
            let display = ["DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| var(v).is_some_and(|d| !d.is_empty()));
            let host_path = std::env::var("PATH").ok();
            let available = |name: &str| crate::desktop::on_path(name, host_path.as_deref());
            if let Some(line) = crate::desktop::terminal(var("CMD_TERMINAL").as_deref(), display, available, title) {
                let mut wrapped = Command::new(&line[0]);
                wrapped.args(&line[1..]).arg(cmd.get_program()).args(cmd.get_args());
                cmd = wrapped;
            }
        }
        cmd.current_dir(&cwd);
        cmd.env_clear();
        for (k, v) in &request.env {
            if !cfg!(windows) && k.eq_ignore_ascii_case("PATH") {
                let host: Vec<String> = v
                    .split(';')
                    .filter(|d| !d.is_empty())
                    .filter_map(|d| self.drives.to_host(d))
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                cmd.env("PATH", host.join(":"));
            } else {
                cmd.env(k, v);
            }
        }
        let (stdin, feed) = self.stdin_for(&request.stdin)?;
        cmd.stdin(stdin);

        // Buffers get an OS pipe each; when stdout and stderr share one (2>&1 into a pipe) the
        // child writes both into the same pipe, so their order survives.
        let mut pipes: Vec<(Rc<std::cell::RefCell<Vec<u8>>>, io::PipeReader)> = Vec::new();
        let mut writers: Vec<(Rc<std::cell::RefCell<Vec<u8>>>, io::PipeWriter)> = Vec::new();
        let mut make = |sink: &Sink, is_err: bool| -> io::Result<Stdio> {
            Ok(match sink {
                Sink::Console => {
                    if is_err {
                        Stdio::from(io::stdout())
                    } else {
                        Stdio::inherit()
                    }
                }
                Sink::ConsoleErr => {
                    if is_err {
                        Stdio::inherit()
                    } else {
                        Stdio::from(io::stderr())
                    }
                }
                Sink::Null => Stdio::null(),
                Sink::File(f) => {
                    let mut f = f.borrow_mut();
                    f.flush()?;
                    let any = f.as_any();
                    let file = match (any.downcast_ref::<OsFile>(), any.downcast_ref::<Terminal>()) {
                        (Some(OsFile(file)), _) | (None, Some(Terminal { file, .. })) => file,
                        _ => return Err(io::Error::other("foreign file")),
                    };
                    Stdio::from(file.try_clone()?)
                }
                Sink::Buffer(b) => match writers.iter().find(|(rc, _)| Rc::ptr_eq(rc, b)) {
                    Some((_, w)) => Stdio::from(w.try_clone()?),
                    None => {
                        let (r, w) = io::pipe()?;
                        let stdio = Stdio::from(w.try_clone()?);
                        writers.push((b.clone(), w));
                        pipes.push((b.clone(), r));
                        stdio
                    }
                },
            })
        };
        let stdout = make(&request.stdout, false)?;
        let stderr = make(&request.stderr, true)?;
        cmd.stdout(stdout);
        cmd.stderr(stderr);
        let mut child = cmd.spawn()?;
        drop(writers);
        drop(cmd);
        if let Some(data) = feed {
            if let Some(mut stdin) = child.stdin.take() {
                std::thread::spawn(move || {
                    let _ = stdin.write_all(&data);
                });
            }
        }
        let readers: Vec<_> = pipes
            .into_iter()
            .map(|(buf, mut r)| {
                let handle = std::thread::spawn(move || {
                    let mut data = Vec::new();
                    let _ = r.read_to_end(&mut data);
                    data
                });
                (buf, handle)
            })
            .collect();
        Ok(Running { child, readers })
    }

    /// Waits for a started program, collects what it wrote into buffers, and returns its code.
    fn finish(&mut self, mut running: Running) -> io::Result<i32> {
        let status = running.child.wait()?;
        for (buf, handle) in running.readers {
            if let Ok(data) = handle.join() {
                buf.borrow_mut().extend_from_slice(&data);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(sig) = status.signal() {
                if sig == libc::SIGINT {
                    crate::interrupt::note();
                }
                return Ok(128 + sig);
            }
        }
        Ok(status.code().unwrap_or(1))
    }
}

/// A pipe end as a file, so that it can be written, read and handed to a child like one.
fn pipe_file<T>(end: T) -> File
where
    T: Into<PipeHandle>,
{
    File::from(end.into())
}

#[cfg(unix)]
type PipeHandle = std::os::fd::OwnedFd;
#[cfg(windows)]
type PipeHandle = std::os::windows::io::OwnedHandle;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_no_size() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let meta = fs::metadata(here).expect("crate folder");
        assert_eq!(info(here, &meta).size, 0);
    }
}
