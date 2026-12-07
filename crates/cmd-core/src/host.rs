//! The ports through which the interpreter reaches the outside world. Every path crossing this
//! boundary is a Windows path (`X:\dir\name`); mapping it onto the real filesystem is the host's job.

use std::any::Any;
use std::cell::RefCell;
use std::io::{self, BufRead, Write};
use std::rc::Rc;

/// What the interpreter needs to know about a file or directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileInfo {
    pub is_dir: bool,
    pub size: u64,
    pub readonly: bool,
    pub hidden: bool,
    /// Runnable as a native program without an extension (a Unix executable bit).
    pub executable: bool,
    /// Last modification, local time.
    pub modified: Option<LocalTime>,
}

/// One entry of a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub info: FileInfo,
}

/// The operating system the host runs on, as `VER` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsVersion {
    /// The product or distribution: `Microsoft Windows`, `Ubuntu 24.04.1 LTS`, `macOS 15.1`.
    pub name: String,
    /// The version in the brackets: Windows' build, the kernel release elsewhere.
    pub version: String,
}

/// A broken-down local timestamp; ordered by time (the weekday follows from the date).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub centisecond: u32,
    /// 0 = Sunday.
    pub weekday: u32,
}

/// A writable file the host opened. `as_any` lets a host recover its own type, for instance to hand
/// the same file to a child process.
pub trait HostFile: Write {
    fn as_any(&self) -> &dyn Any;
}

/// A shared writable file.
pub type SharedFile = Rc<RefCell<Box<dyn HostFile>>>;

/// A readable stream the host opened, such as the reading end of a pipe. `as_any` lets a host
/// recover its own type to hand the stream to a child process.
pub trait HostStream: BufRead {
    fn as_any(&self) -> &dyn Any;
}

/// A shared readable stream.
pub type SharedStream = Rc<RefCell<Box<dyn HostStream>>>;

/// A program started without waiting for it.
pub type ChildId = u32;

/// What `MKLINK` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// A symbolic link to a file.
    File,
    /// A symbolic link to a directory (`/D`).
    Directory,
    /// A hard link (`/H`).
    Hard,
    /// A junction (`/J`).
    Junction,
}

/// One running process, as `TASKLIST` shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub name: String,
    pub pid: u32,
    /// Resident memory in KiB.
    pub memory_kib: u64,
}

/// The result of waiting for one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Pressed(char),
    TimedOut,
    /// The console has no more input.
    End,
}

/// Where a stream of output goes.
#[derive(Clone)]
pub enum Sink {
    Console,
    ConsoleErr,
    Null,
    File(SharedFile),
    Buffer(Rc<RefCell<Vec<u8>>>),
}

/// Where a stream of input comes from.
#[derive(Clone)]
pub enum Source {
    Console,
    Null,
    /// A file, by Windows path.
    File(String),
    /// Bytes produced by the left side of a pipe, with a shared read position.
    Bytes(Rc<RefCell<io::Cursor<Vec<u8>>>>),
    /// A stream that delivers its data as it is produced: the reading end of a pipe.
    Stream(SharedStream),
}

/// A request to run a program.
pub struct SpawnRequest {
    /// The resolved program, as a Windows path.
    pub program: String,
    /// The arguments after the program name, split by the Windows rules.
    pub args: Vec<String>,
    /// The arguments exactly as written, for hosts that pass a raw command line.
    pub raw_args: String,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub stdin: Source,
    pub stdout: Sink,
    pub stderr: Sink,
    /// False for `START` without `/WAIT`.
    pub wait: bool,
}

/// Everything the interpreter needs from its platform.
pub trait Host {
    /// Writes to the console's output (`err == false`) or error stream.
    fn console_write(&mut self, err: bool, data: &[u8]);
    /// Reads one line from the console, without its line ending; `None` at end of input.
    fn console_read_line(&mut self) -> Option<String>;
    /// Waits for one key press (`PAUSE`).
    fn console_wait_key(&mut self) {
        self.console_read_line();
    }
    /// Clears the screen.
    fn console_clear(&mut self) {}
    /// Sets the window title.
    fn console_title(&mut self, _title: &str) {}
    /// True when the console is an interactive terminal.
    fn is_interactive(&self) -> bool {
        false
    }

    fn metadata(&self, path: &str) -> Option<FileInfo>;
    /// The existing path spelled with the case it has on disk.
    fn canonicalize(&self, path: &str) -> Option<String> {
        self.metadata(path).map(|_| path.to_string())
    }
    fn read_dir(&self, path: &str) -> io::Result<Vec<DirEntry>>;
    fn read_file(&self, path: &str) -> io::Result<Vec<u8>>;
    fn create_file(&mut self, path: &str, append: bool) -> io::Result<Box<dyn HostFile>>;
    fn remove_file(&mut self, path: &str) -> io::Result<()>;
    fn create_dir(&mut self, path: &str) -> io::Result<()>;
    fn remove_dir(&mut self, path: &str) -> io::Result<()>;
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
    fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        let data = self.read_file(from)?;
        let mut f = self.create_file(to, false)?;
        f.write_all(&data)
    }

    /// Runs a program and returns its exit code.
    fn spawn(&mut self, request: SpawnRequest) -> io::Result<i32>;

    /// An OS pipe: what is written to the sink can be read from the source as it arrives. `None`
    /// when the host has none; pipes are then buffered (the left side runs first).
    fn pipe(&mut self) -> Option<(Source, Sink)> {
        None
    }
    /// Starts a program without waiting for it; [`Host::wait_child`] collects its exit code. Only
    /// called on a host whose [`Host::pipe`] returns a pipe.
    fn spawn_background(&mut self, _request: SpawnRequest) -> io::Result<ChildId> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no background programs"))
    }
    /// Waits for a program started with [`Host::spawn_background`] and returns its exit code.
    fn wait_child(&mut self, _child: ChildId) -> i32 {
        0
    }

    /// Makes a link at `link` pointing at `target`. `target` is as written: relative to the
    /// link's directory unless absolute.
    fn create_link(&mut self, _link: &str, _target: &str, _kind: LinkKind) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "links are not supported"))
    }

    /// The running processes.
    fn processes(&mut self) -> Vec<ProcessInfo> {
        Vec::new()
    }

    /// Waits for one key at the console, at most `timeout_ms` when given. The default reads a
    /// line and takes its first character.
    fn console_read_key(&mut self, _timeout_ms: Option<u64>) -> Key {
        match self.console_read_line() {
            Some(line) => line.chars().next().map_or(Key::Pressed('\r'), Key::Pressed),
            None => Key::End,
        }
    }

    /// Waits (`TIMEOUT`).
    fn sleep(&mut self, _milliseconds: u64) {}

    fn now(&self) -> LocalTime;
    fn random(&mut self) -> u32;
    /// The operating system (`VER`, `$V`).
    fn os_version(&self) -> OsVersion {
        OsVersion { name: "Microsoft Windows".into(), version: "10.0.19045".into() }
    }
    /// The line ending the console expects.
    fn newline(&self) -> &'static str {
        "\n"
    }
}
