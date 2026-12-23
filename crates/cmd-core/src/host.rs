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
    pub system: bool,
    pub archive: bool,
    /// Runnable as a native program without an extension (a Unix executable bit).
    pub executable: bool,
    /// Last modification, local time.
    pub modified: Option<LocalTime>,
    /// The nanoseconds of the last modification within its second, so that files written within
    /// the same hundredth of a second still sort by time (`DIR /OD`).
    pub modified_nanos: u32,
}

/// One entry of a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub info: FileInfo,
}

/// The DOS attributes `ATTRIB` changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub readonly: bool,
    pub hidden: bool,
    pub system: bool,
    pub archive: bool,
}

/// The host's memory (`MEM`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryInfo {
    pub total_kib: u64,
    pub available_kib: u64,
}

/// Who runs this process (`WHOAMI`), in the numbers a Unix host knows its accounts by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// The effective user id; 0 is root.
    pub uid: u32,
    /// The account's name.
    pub user: String,
    /// The primary and the supplementary groups: id and name, the primary one first.
    pub groups: Vec<(u32, String)>,
    /// The login session's id.
    pub session: u32,
}

/// One network adapter (`IPCONFIG`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interface {
    /// `eth0`, `wlan0`, `enp3s0`.
    pub name: String,
    /// The interface index (`ROUTE PRINT`'s interface list and IPv6 `If` column); 0 when unknown.
    pub index: u32,
    /// What the hardware calls itself; the name when unknown.
    pub description: String,
    pub mac: Option<[u8; 6]>,
    pub up: bool,
    pub wireless: bool,
    pub loopback: bool,
    pub ipv4: Vec<(std::net::Ipv4Addr, u8)>,
    /// Address, prefix length, scope (interface index for a link-local address, else 0).
    pub ipv6: Vec<(std::net::Ipv6Addr, u8, u32)>,
    pub gateways: Vec<std::net::IpAddr>,
    pub dhcp: bool,
}

/// The host's network configuration (`IPCONFIG`, `NSLOOKUP`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkInfo {
    pub host_name: String,
    /// The DNS search domain.
    pub domain: Option<String>,
    pub dns_servers: Vec<std::net::IpAddr>,
    pub interfaces: Vec<Interface>,
}

/// What `IPCONFIG` asks the host to do to its network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkAction {
    /// `/FLUSHDNS`: empty the resolver cache.
    FlushDns,
    /// `/RELEASE [adapter]`: give up the leases of the adapters matching the name (all without).
    Release(Option<String>),
    /// `/RENEW [adapter]`: ask for the leases again.
    Renew(Option<String>),
}

/// One entry of the resolver cache (`IPCONFIG /DISPLAYDNS`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedRecord {
    pub name: String,
    /// The record type, `A`, `AAAA`, `CNAME`, ….
    pub kind: String,
    /// The record's data as the resolver prints it.
    pub data: String,
    /// Seconds the record stays cached; `None` when the resolver does not say.
    pub ttl: Option<u32>,
}

/// Why a download failed (`CERTUTIL -urlcache`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadError {
    /// The server's name could not be resolved.
    UnknownHost,
    /// Nothing answered at the address.
    NoConnection,
    /// The server answered with this HTTP status.
    Status(u16),
    /// The host has no download tool.
    NoTool,
    /// Anything else.
    Other,
}

/// A route of the host (`NETSTAT -r`, `ROUTE PRINT`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub destination: std::net::IpAddr,
    /// Prefix length of the destination (`/24` → 24).
    pub prefix: u8,
    /// `None`: the destination is on the link.
    pub gateway: Option<std::net::IpAddr>,
    /// The adapter the route leaves through.
    pub interface: String,
    pub metric: u32,
}

/// The traffic counters of one adapter (`NETSTAT -e`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InterfaceCounters {
    pub name: String,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_multicast: u64,
    pub rx_drop: u64,
    pub rx_errors: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_drop: u64,
    pub tx_errors: u64,
}

/// What `PING` asks the host's own ping for: a target that is not answered in-process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingRequest {
    pub target: String,
    /// Echo requests to send; `None` until interrupted (`-t`).
    pub count: Option<u64>,
    /// Payload bytes (`-l`).
    pub size: u32,
    /// How long to wait for each reply (`-w`).
    pub timeout_ms: u64,
    /// Time to live (`-i`); the host's default when `None`.
    pub ttl: Option<u8>,
    /// Do not fragment (`-f`).
    pub dont_fragment: bool,
    pub v4: bool,
    pub v6: bool,
}

/// What the host's ping reports, one event per line `PING` prints.
#[derive(Clone, Debug, PartialEq)]
pub enum PingEvent {
    /// The target resolved to `address`; the first event.
    Start { address: std::net::IpAddr },
    /// The target name could not be resolved.
    UnknownHost,
    /// An echo reply: payload bytes, round trip in milliseconds, time to live.
    Reply { from: std::net::IpAddr, bytes: u32, time_ms: f64, ttl: Option<u8> },
    /// No reply within the timeout.
    Timeout,
    /// A router answered that the destination cannot be reached.
    Unreachable { from: std::net::IpAddr },
    /// A router answered that the time to live ran out.
    TtlExpired { from: std::net::IpAddr },
}

/// A ping the host is running, read with [`Host::ping_next`].
pub type PingId = u32;

/// A socket (`NETSTAT`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub udp: bool,
    pub local: std::net::SocketAddr,
    /// `None` for an unconnected UDP socket.
    pub remote: Option<std::net::SocketAddr>,
    /// TCP only: `LISTENING`, `ESTABLISHED`, … in cmd.exe's words.
    pub state: String,
    pub pid: Option<u32>,
}

/// A medium about to be formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatTarget {
    /// Bytes.
    pub size: u64,
    /// A disk image rather than a device.
    pub image: bool,
}

/// What `FORMAT` asks the host to make.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormatRequest {
    /// Upper case, one of [`Host::file_systems`]; `None` lets the size decide.
    pub file_system: Option<String>,
    pub label: Option<String>,
    pub serial: u32,
    /// Bytes per allocation unit (`/A:`).
    pub cluster: Option<u32>,
}

/// Whether a drive can be used right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveState {
    /// Its root can be read.
    Ready,
    /// The drive exists, but holds no medium the host can reach (empty, unmounted, no permission).
    NotReady,
    /// No such drive.
    Missing,
}

/// What stands behind a drive letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    /// A directory of the host (`C:` home, `Z:` root, a `CMD_DRIVES` entry).
    Fixed,
    /// A floppy or portable disk.
    Removable,
    /// An optical disc.
    Optical,
    /// A disk image file.
    Image,
    /// A letter `SUBST` made.
    Substituted,
}

/// One drive letter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveInfo {
    pub letter: char,
    pub kind: DriveKind,
    pub state: DriveState,
}

/// The file system behind a drive (`VOL`, `LABEL`, `TREE`, `DIR`, `FORMAT`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeInfo {
    pub label: Option<String>,
    /// Shown as `XXXX-XXXX`.
    pub serial: u32,
    /// `FAT32`, `exFAT`, `NTFS`, `ext4`, …
    pub file_system: String,
    /// Bytes.
    pub total: u64,
    /// Bytes available to the user.
    pub free: u64,
    /// Bytes per allocation unit.
    pub cluster: u64,
}

/// A mounted or mountable file system, as `MOUNTVOL` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// `\\?\Volume{guid}\`.
    pub name: String,
    /// Windows paths with a trailing backslash; empty when not mounted.
    pub mount_points: Vec<String>,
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
    /// The file is the terminal (`>con`): it gets text as the console does, in Unicode whatever
    /// code page `CHCP` selected (spec §3).
    fn is_terminal(&self) -> bool {
        false
    }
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

/// The session a process belongs to, by the name Windows gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionKind {
    /// No user's session: a daemon.
    #[default]
    Services,
    /// A login at this machine.
    Console,
    /// A login from another machine.
    Remote,
}

/// One running process, as `TASKLIST` shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessInfo {
    pub name: String,
    pub pid: u32,
    /// Resident memory in KiB.
    pub memory_kib: u64,
    /// The parent's PID; 0 when unknown.
    pub parent: u32,
    pub session_kind: SessionKind,
    /// The session's number; 0 for [`SessionKind::Services`].
    pub session: u32,
    /// Whether it runs or waits as usual; not so for a stopped process or a zombie.
    pub running: bool,
    /// The account it runs under; `None` when unknown.
    pub user: Option<String>,
    /// Processor time used, in seconds.
    pub cpu_seconds: u64,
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
    /// For each of `args`, whether a quote took part in it (such an argument is never
    /// wildcard-expanded, spec §8).
    pub quoted: Vec<bool>,
    /// The arguments exactly as written, for hosts that pass a raw command line.
    pub raw_args: String,
    pub cwd: String,
    pub env: Vec<(String, String)>,
    pub stdin: Source,
    pub stdout: Sink,
    pub stderr: Sink,
    /// False for `START` without `/WAIT`.
    pub wait: bool,
    /// `START` without `/B`: the program wants a window of its own, with this title. The host
    /// gives it one where it can and runs it in place otherwise.
    pub window: Option<String>,
}

/// Everything the interpreter needs from its platform.
pub trait Host {
    /// Writes to the console's output (`err == false`) or error stream.
    fn console_write(&mut self, err: bool, data: &[u8]);
    /// True once a write to the console's standard output found its reader gone: this process's
    /// output is a pipe whose other end was closed (spec §5.2).
    fn console_output_closed(&self) -> bool {
        false
    }
    /// Reads one line from the console, without its line ending; `None` at end of input.
    fn console_read_line(&mut self) -> Option<String>;
    /// Reports, and clears, whether the user interrupted (Ctrl+C) since the last call.
    fn take_interrupt(&mut self) -> bool {
        false
    }
    /// Waits for one key press (`PAUSE`).
    fn console_wait_key(&mut self) {
        self.console_read_line();
    }
    /// Reads a command line at the interactive prompt, with line editing, history and file name
    /// completion relative to `cwd` where the console offers them.
    fn console_edit_line(&mut self, _cwd: &str) -> Option<String> {
        self.console_read_line()
    }
    /// The command lines typed at the prompt so far, oldest first (`DOSKEY /HISTORY`).
    fn console_history(&self) -> Vec<String> {
        Vec::new()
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
    /// The terminal, opened for writing, for `>con` (spec §5.2): it stays the screen while stdout is
    /// redirected. `None` when there is none; `CON` is stdout then.
    fn open_terminal(&mut self) -> Option<Box<dyn HostFile>> {
        None
    }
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

    /// This interpreter's own executable, as a Windows path: what a pipe side that is internal
    /// runs in, as cmd.exe runs it in a child cmd.exe (spec §5.2). `None` when the host cannot
    /// start it; such sides are then run one after the other.
    fn this_interpreter(&self) -> Option<String> {
        None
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
    /// The file names of the shared libraries a process has loaded (`TASKLIST /M`).
    fn process_modules(&mut self, _pid: u32) -> Vec<String> {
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
    /// Sets the system clock to a local time (`DATE`, `TIME`). `PermissionDenied` when the
    /// process may not.
    fn set_clock(&mut self, _time: LocalTime) -> io::Result<()> {
        Err(io::ErrorKind::PermissionDenied.into())
    }
    fn random(&mut self) -> u32;
    /// The state of a drive; a medium that is not mounted may get mounted to answer (`X:`, `CD`).
    fn drive_state(&mut self, drive: char) -> DriveState {
        match self.metadata(&format!("{drive}:\\")) {
            Some(m) if m.is_dir => DriveState::Ready,
            _ => DriveState::Missing,
        }
    }
    /// Every drive letter, in letter order.
    fn drives(&self) -> Vec<DriveInfo> {
        Vec::new()
    }
    /// `SUBST X: dir` (`Some`) or `SUBST X: /D` (`None`). `AlreadyExists`: the letter is taken;
    /// `NotFound`: the directory is missing, or the letter is not substituted.
    fn substitute(&mut self, _drive: char, _target: Option<&str>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// `START document`: opens a file, folder or URL with the program the desktop associates with
    /// it, in the folder `cwd`. A Windows path is a path of this host's drives.
    fn open_document(&mut self, _target: &str, _cwd: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// `PUSHD \\server\share`: puts the share on a drive letter (`Some`), or takes it off again
    /// (`None`). `NotFound`: the share cannot be reached; `AlreadyExists`: the letter is taken.
    fn map_share(&mut self, _drive: char, _share: Option<&str>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The letters `SUBST` made, with their directories.
    fn substitutions(&self) -> Vec<(char, String)> {
        Vec::new()
    }
    /// `JOIN X: dir` (`Some`) or `JOIN X: /D` (`None`). `DirectoryNotEmpty`, `NotFound` (no such
    /// drive or join), `InvalidInput` (a drive that cannot be joined).
    fn join(&mut self, _drive: char, _dir: Option<&str>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The joined drives, with the directories they appear as.
    fn joins(&self) -> Vec<(char, String)> {
        Vec::new()
    }
    /// The file system behind a drive.
    fn volume(&mut self, _drive: char) -> Option<VolumeInfo> {
        None
    }
    /// Sets (or with an empty name removes) a drive's volume label.
    fn set_label(&mut self, _drive: char, _label: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The file systems the host knows, mounted or not.
    fn volumes(&mut self) -> Vec<Volume> {
        Vec::new()
    }
    /// `MOUNTVOL X: /D` (remove the letter) or `/P` (also unmount).
    fn remove_drive(&mut self, _drive: char, _unmount: bool) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// `MOUNTVOL X: \\?\Volume{…}\`: gives a volume a letter, mounting it when needed.
    fn assign_volume(&mut self, _drive: char, _volume: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// `MOUNTVOL X: /S`: gives the EFI system partition a letter, mounting it when needed.
    /// `NotFound`: the host has none; `AlreadyExists`: the letter is taken.
    fn assign_system_partition(&mut self, _drive: char) -> io::Result<()> {
        Err(io::ErrorKind::NotFound.into())
    }
    /// `MOUNTVOL /R`: removes the letters of volumes that are no longer there.
    fn remove_stale_drives(&mut self) {}
    /// `MOUNTVOL /N` (false) and `/E` (true): whether using a drive mounts its medium.
    fn set_automount(&mut self, _on: bool) {}

    /// Changes a file's DOS attributes.
    fn set_attributes(&mut self, _path: &str, _attributes: Attributes) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The host's memory.
    fn memory(&self) -> Option<MemoryInfo> {
        None
    }
    /// Who runs this process; `None` when the host does not know accounts by number.
    fn identity(&self) -> Option<Identity> {
        None
    }
    /// The host's network configuration.
    fn network(&self) -> Option<NetworkInfo> {
        None
    }
    /// The host's sockets.
    fn connections(&self) -> Vec<Connection> {
        Vec::new()
    }
    /// Sends one UDP datagram and returns the first answer (`NSLOOKUP`'s DNS queries).
    fn udp_exchange(
        &mut self,
        _server: std::net::SocketAddr,
        _request: &[u8],
        _timeout_ms: u64,
    ) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Flushes the resolver cache or releases/renews leases (`IPCONFIG /FLUSHDNS /RELEASE /RENEW`).
    /// `PermissionDenied`: the caller lacks the privilege; `NotFound`: no adapter matches;
    /// `Unsupported`: the host has no tool for it.
    fn network_action(&mut self, _action: &NetworkAction) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The resolver cache (`IPCONFIG /DISPLAYDNS`); `None` when the host cannot show it.
    fn dns_cache(&self) -> Option<Vec<CachedRecord>> {
        None
    }
    /// The contents of a URL (`CERTUTIL -urlcache`).
    fn download(&mut self, _url: &str) -> Result<Vec<u8>, DownloadError> {
        Err(DownloadError::NoTool)
    }
    /// The host's routes, IPv4 and IPv6.
    fn routes(&self) -> Vec<Route> {
        Vec::new()
    }
    /// The traffic counters of every adapter.
    fn interface_counters(&self) -> Vec<InterfaceCounters> {
        Vec::new()
    }
    /// The protocol counters of the host's IP stack, named `Protocol.Counter` as the SNMP MIBs
    /// (RFC 4293, 4022, 4113, 4292) name them: `Ip.InReceives`, `Tcp.ActiveOpens`, `Ip6.InReceives`.
    fn protocol_counters(&self) -> Vec<(String, i64)> {
        Vec::new()
    }
    /// Starts the host's ping (`PING` of a target that is not loopback). `Unsupported`: the host
    /// has none.
    fn ping_start(&mut self, _request: &PingRequest) -> io::Result<PingId> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The next event of a running ping, as it happens; `None` when it has ended.
    fn ping_next(&mut self, _ping: PingId) -> Option<PingEvent> {
        None
    }
    /// Stops a running ping early (the output went away, or Ctrl+C).
    fn ping_stop(&mut self, _ping: PingId) {}
    /// Ends a process: asks it to (`force` false, SIGTERM) or kills it (SIGKILL).
    fn kill(&mut self, _pid: u32, _force: bool) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The file systems `FORMAT` can make, upper case: the Windows names it maps (`FAT`, `FAT32`,
    /// `EXFAT`, `NTFS`) when their tools are there, and every other `mkfs.*` the host has (`EXT4`, …).
    fn file_systems(&self) -> Vec<String> {
        Vec::new()
    }
    /// Gets a removable medium or disk image ready for `FORMAT`: unmounted, and for an image of
    /// `floppy_bytes` created or resized. `InvalidInput`: the drive is neither.
    fn format_prepare(&mut self, _drive: char, _floppy_bytes: Option<u64>) -> io::Result<FormatTarget> {
        Err(io::ErrorKind::InvalidInput.into())
    }
    /// Writes zeros over `len` bytes of the prepared medium from `offset` (a full format).
    fn format_erase(&mut self, _drive: char, _offset: u64, _len: u64) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Makes the file system; returns the new boot sector.
    fn format_make(&mut self, _drive: char, _request: &FormatRequest) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// Mounts the medium again after a format or `SYS`.
    fn format_finish(&mut self, _drive: char) {}
    /// Makes a removable medium or disk image bootable (`SYS`). `NotFound`: no boot loader tool.
    fn make_bootable(&mut self, _drive: char) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// The console's size in columns and lines, when it is a terminal (`MODE CON`).
    fn console_size(&self) -> Option<(u16, u16)> {
        None
    }
    /// Asks the terminal to take this size (`MODE CON COLS= LINES=`); false when it cannot.
    fn console_resize(&mut self, _columns: u16, _lines: u16) -> bool {
        false
    }
    /// Puts text on the clipboard (`CLIP`); false when there is no clipboard to reach.
    fn set_clipboard(&mut self, _text: &str) -> bool {
        false
    }
    /// The saved registry in `.reg` text (`REG`, `SETX`); `None` when nothing was saved yet.
    fn registry_load(&self) -> Option<String> {
        None
    }
    /// Saves the registry, in `.reg` text.
    fn registry_save(&mut self, _text: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// The operating system (`VER`, `$V`).
    fn os_version(&self) -> OsVersion {
        OsVersion { name: "Microsoft Windows".into(), version: "10.0.19045".into() }
    }
    /// The line ending the console expects.
    fn newline(&self) -> &'static str {
        "\n"
    }
}
