//! The ports through which the interpreter reaches the outside world. Every path crossing this
//! boundary is a Windows path (`X:\dir\name`); mapping it onto the real filesystem is the host's job.

use std::any::Any;
use std::cell::RefCell;
use std::io::{self, Write};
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

/// A broken-down local timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

    /// Waits (`TIMEOUT`).
    fn sleep(&mut self, _milliseconds: u64) {}

    fn now(&self) -> LocalTime;
    fn random(&mut self) -> u32;
    /// The line ending the console expects.
    fn newline(&self) -> &'static str {
        "\n"
    }
}
