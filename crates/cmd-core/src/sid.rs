//! The Windows security identifiers of a Unix identity (`WHOAMI`, spec §8). Users and groups map as
//! Samba maps them (*Unix User* `S-1-22-1-uid`, *Unix Group* `S-1-22-2-gid`), which can be undone;
//! the well-known ones are Windows' own (MS-DTYP §2.4.2.4, *Well-Known SID Structures*).

use crate::host::Identity;

/// The mandatory level of an elevated administrator: what scripts look for to test for elevation.
pub const HIGH_LEVEL: &str = "S-1-16-12288";
/// The mandatory level of an ordinary user.
pub const MEDIUM_LEVEL: &str = "S-1-16-8192";

/// The SID of a Unix user.
pub fn of_user(uid: u32) -> String {
    format!("S-1-22-1-{uid}")
}

/// The SID of a Unix group.
pub fn of_group(gid: u32) -> String {
    format!("S-1-22-2-{gid}")
}

/// The SID of a login session.
pub fn of_logon(session: u32) -> String {
    format!("S-1-5-5-0-{session}")
}

impl Identity {
    /// Root stands for an elevated administrator.
    pub fn elevated(&self) -> bool {
        self.uid == 0
    }
}
