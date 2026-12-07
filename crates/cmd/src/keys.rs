//! One key from the console, for `CHOICE`. On a Unix terminal the key is taken as it is pressed
//! (no Enter), within the timeout; elsewhere a line is read and its first character taken.

use cmd_core::host::Key;

pub fn read_key(timeout_ms: Option<u64>) -> Key {
    #[cfg(unix)]
    {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            return unix::read_key(timeout_ms);
        }
    }
    let _ = timeout_ms;
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) | Err(_) => Key::End,
        Ok(_) => line.chars().next().map_or(Key::Pressed('\r'), Key::Pressed),
    }
}

#[cfg(unix)]
mod unix {
    use cmd_core::host::Key;

    /// Restores the terminal when dropped, also when the read fails.
    struct Raw(libc::termios);

    impl Drop for Raw {
        fn drop(&mut self) {
            // SAFETY: restores attributes previously read from the same descriptor.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0);
            }
        }
    }

    pub fn read_key(timeout_ms: Option<u64>) -> Key {
        // SAFETY: plain termios/poll/read calls on stdin with properly initialised structures.
        unsafe {
            let mut old: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut old) != 0 {
                return Key::End;
            }
            let mut raw = old;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw);
            let _restore = Raw(old);
            let mut fds = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
            let wait = timeout_ms.map_or(-1, |t| t.min(i32::MAX as u64) as i32);
            match libc::poll(&mut fds, 1, wait) {
                0 => return Key::TimedOut,
                n if n < 0 => return Key::End,
                _ => {}
            }
            let mut bytes = [0u8; 4];
            if libc::read(libc::STDIN_FILENO, bytes.as_mut_ptr().cast(), 1) != 1 {
                return Key::End;
            }
            // A multi-byte UTF-8 key arrives as one burst.
            let len = match bytes[0] {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            for i in 1..len {
                if libc::read(libc::STDIN_FILENO, bytes[i..].as_mut_ptr().cast(), 1) != 1 {
                    break;
                }
            }
            std::str::from_utf8(&bytes[..len])
                .ok()
                .and_then(|s| s.chars().next())
                .map_or(Key::Pressed(bytes[0] as char), Key::Pressed)
        }
    }
}
