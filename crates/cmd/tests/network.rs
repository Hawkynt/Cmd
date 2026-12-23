//! The network tools against the real host (`docs/SPEC.md` §6, §8): the host's `ping`, and DNS
//! questions to a fake server on a local UDP port, downloads from one on a local TCP port. Nothing here leaves the machine except the one
//! echo `PING` sends to a documentation address (RFC 5737), which nobody answers.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn cmd(line: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cmd"))
        .args(["/c", line])
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

// Given a target nobody answers and `-w 500`, PING gives up on the echo after half a second, as
// ping.exe does, instead of the host ping's own default of seconds.
#[test]
#[ignore = "OsIntegration: runs the host's ping"]
fn ping_waits_only_as_long_as_w_says() {
    let start = Instant::now();
    let out = cmd("ping -n 1 -w 500 192.0.2.1");
    let elapsed = start.elapsed();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(elapsed < Duration::from_millis(1800), "took {elapsed:?}:\n{text}");
    assert!(text.contains("Pinging 192.0.2.1 with 32 bytes of data:"), "{text}");
    assert!(text.contains("Packets: Sent = 1,"), "{text}");
}

/// A DNS server on a free local port that knows one MX record and answers everything else with
/// NXDOMAIN, for as many questions as `answers` says.
fn fake_dns(answers: usize) -> u16 {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 512];
        for _ in 0..answers {
            let Ok((n, from)) = socket.recv_from(&mut buffer) else { return };
            let request = &buffer[..n];
            let mut end = 12;
            while request[end] != 0 {
                end += 1 + request[end] as usize;
            }
            end += 5;
            let mx = request[12..end - 4].eq_ignore_ascii_case(b"\x04mail\x04test\x00") && request[end - 3] == 15;
            let mut m = request[..2].to_vec();
            m.extend([0x81, if mx { 0x80 } else { 0x83 }, 0, 1, 0, u8::from(mx), 0, 0, 0, 0]);
            m.extend(&request[12..end]);
            if mx {
                m.extend([0xC0, 12, 0, 15, 0, 1, 0, 0, 0x0E, 0x10, 0, 7, 0, 10, 2, b'm', b'x', 0xC0, 12]);
            }
            socket.send_to(&m, from).unwrap();
        }
    });
    port
}

// Given a DNS server on another port, `-port=` and `-type=mx` reach it and its MX record is listed
// in nslookup.exe's layout.
#[test]
#[ignore = "OsIntegration: a UDP DNS server on a local port"]
fn nslookup_asks_a_local_server_on_another_port() {
    let port = fake_dns(2);
    let out = cmd(&format!("nslookup -type=mx -port={port} -timeout=2 mail.test 127.0.0.1"));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Server:  UnKnown\nAddress:  127.0.0.1\n\nmail.test\tMX preference = 10, mail exchanger = mx.mail.test\n"
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), "Non-authoritative answer:\n");
    assert_eq!(out.status.code(), Some(0));
}

// Given an interval, NETSTAT repeats its output until the reader goes away.
#[test]
#[ignore = "OsIntegration: reads the host's interface counters for two seconds"]
fn netstat_repeats_until_the_output_goes_away() {
    let start = Instant::now();
    let out = cmd("netstat -e 1 | head -n 12");
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.matches("Interface Statistics").count(), 2, "{text}");
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// An HTTP server on a free local port that has `/f.txt` and nothing else, for `answers` requests.
fn fake_http(answers: usize) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for _ in 0..answers {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(n) if n > 0 => request.extend(&buffer[..n]),
                    _ => break,
                }
            }
            let (status, body) = match request.starts_with(b"GET /f.txt ") {
                true => ("200 OK", "served\r\n"),
                false => ("404 Not Found", "no such file"),
            };
            let length = body.len();
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}");
        }
    });
    port
}

// Given a server on a local port, `-urlcache` downloads a file through the host's curl or wget, and
// a missing one is certutil.exe's 404 (recorded).
#[test]
#[ignore = "OsIntegration: an HTTP server on a local port, the host's curl or wget"]
fn certutil_downloads_from_a_local_server() {
    let port = fake_http(2);
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("certutil-download.txt");
    let _ = std::fs::remove_file(&file);
    let out = cmd(&format!("certutil -urlcache -split -f http://127.0.0.1:{port}/f.txt certutil-download.txt"));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "****  Online  ****\nCertUtil: -URLCache command completed successfully.\n"
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"served\r\n");
    std::fs::remove_file(&file).unwrap();
    let out = cmd(&format!("certutil -urlcache -split -f http://127.0.0.1:{port}/none.txt certutil-download.txt"));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "****  Online  ****\nCertUtil: -URLCache command FAILED: 0x80190194 (-2145844844 HTTP_E_STATUS_NOT_FOUND)\n\
         CertUtil: Not found (404).\n"
    );
}

// Given an environment without COMPUTERNAME, as Unix systems have it, when a session starts, then
// the variable is the computer's name, also where there is no /etc/hostname (macOS).
#[test]
fn computername_is_filled_in_on_every_system() {
    let run = |line: &str| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_cmd"));
        let out = cmd.args(["/d", "/c", line]).env_remove("COMPUTERNAME").output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let name = run("echo %COMPUTERNAME%");
    assert!(!name.is_empty() && name != "%COMPUTERNAME%", "{name}");
    assert_eq!(name.to_lowercase(), run("hostname").to_lowercase());
}
