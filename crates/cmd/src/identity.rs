//! Who runs this process (`WHOAMI`): the effective user, its groups and its session, from the C
//! library's account database.

use std::ffi::CStr;

use cmd_core::host::Identity;

/// The name the group database has for `gid`.
fn group_name(gid: libc::gid_t) -> Option<String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: a zeroed `group` is only read after `getgrgid_r` filled it in.
    let mut group: libc::group = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call, and `buffer.len()` is the buffer's length.
    let failed = unsafe { libc::getgrgid_r(gid, &mut group, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if failed != 0 || found.is_null() {
        return None;
    }
    // SAFETY: on success `gr_name` is a NUL-terminated string inside `buffer`, which is still alive.
    Some(unsafe { CStr::from_ptr(group.gr_name) }.to_string_lossy().into_owned())
}

/// The name the user database has for `uid`.
pub fn user_name(uid: libc::uid_t) -> Option<String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: a zeroed `passwd` is only read after `getpwuid_r` filled it in.
    let mut user: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call, and `buffer.len()` is the buffer's length.
    let failed = unsafe { libc::getpwuid_r(uid, &mut user, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if failed != 0 || found.is_null() {
        return None;
    }
    // SAFETY: on success `pw_name` is a NUL-terminated string inside `buffer`, which is still alive.
    Some(unsafe { CStr::from_ptr(user.pw_name) }.to_string_lossy().into_owned())
}

/// The ids of the primary group and the supplementary ones, the primary one first, each once.
fn group_ids() -> Vec<libc::gid_t> {
    // SAFETY: `getegid` cannot fail; `getgroups` with size 0 only counts.
    let (primary, count) = unsafe { (libc::getegid(), libc::getgroups(0, std::ptr::null_mut())) };
    let mut ids = vec![0; usize::try_from(count).unwrap_or(0)];
    // SAFETY: `ids` has room for `count` ids.
    let got = unsafe { libc::getgroups(count.max(0), ids.as_mut_ptr()) };
    ids.truncate(usize::try_from(got).unwrap_or(0));
    ids.retain(|id| *id != primary);
    ids.insert(0, primary);
    ids
}

/// The identity of this process.
pub fn current() -> Identity {
    // SAFETY: neither call has preconditions; `getsid(0)` asks about this process.
    let (uid, session) = unsafe { (libc::geteuid(), libc::getsid(0)) };
    Identity {
        uid,
        user: user_name(uid).unwrap_or_else(|| uid.to_string()),
        groups: group_ids().into_iter().map(|id| (id, group_name(id).unwrap_or_else(|| id.to_string()))).collect(),
        session: u32::try_from(session).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_process_has_a_name_and_a_primary_group() {
        let me = super::current();
        assert!(!me.user.is_empty());
        assert!(!me.groups.is_empty());
        let mut ids: Vec<u32> = me.groups.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), me.groups.len(), "every group once");
    }
}
