//! Ctrl+C (spec §8, "Interrupting a batch file"): the interpreter takes SIGINT with a handler that
//! only records it, so a batch file can ask *Terminate batch job (Y/N)?* before its next command.
//! A handler, unlike ignoring the signal, is reset when a child program starts, so the child still
//! stops.

use std::sync::atomic::{AtomicBool, Ordering};

/// An interrupt arrived and nobody has taken it yet.
static PENDING: AtomicBool = AtomicBool::new(false);
/// A second interrupt before the first was taken ends the process (`cmd /c`, `cmd script.bat`).
static SECOND_ENDS: AtomicBool = AtomicBool::new(false);

/// Installs the handler. With `second_ends`, a second Ctrl+C before the first was taken ends the
/// interpreter with exit code 130, so a long-running built-in can always be stopped.
pub fn install(second_ends: bool) {
    SECOND_ENDS.store(second_ends, Ordering::SeqCst);
    #[cfg(unix)]
    {
        extern "C" fn on_interrupt(_: libc::c_int) {
            if PENDING.swap(true, Ordering::SeqCst) && SECOND_ENDS.load(Ordering::SeqCst) {
                // SAFETY: _exit is async-signal-safe.
                unsafe { libc::_exit(130) }
            }
        }
        // SAFETY: installs an async-signal-safe handler that touches only atomics.
        unsafe {
            libc::signal(libc::SIGINT, on_interrupt as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
}

/// Records an interrupt the handler did not see (a child that died of SIGINT; Unix only).
#[cfg(unix)]
pub fn note() {
    PENDING.store(true, Ordering::SeqCst);
}

/// Whether an interrupt arrived since the last call; clears it.
pub fn take() -> bool {
    PENDING.swap(false, Ordering::SeqCst)
}
