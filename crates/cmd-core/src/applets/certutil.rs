//! `CERTUTIL [-f] -hashfile file [algorithm]`, `-encode in out`, `-decode in out` (cmd only): the
//! verbs batch files use certutil for. Texts and ERRORLEVELs (HRESULTs) recorded from Windows'
//! `certutil.exe` (spec §7).

use super::done;
use crate::argv::split_program_args;
use crate::digest::{Algorithm, base64_decode, base64_encode, hex};
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};

/// An HRESULT with the texts certutil prints for it.
struct Failure {
    code: u32,
    /// What the code is, after the hex: `(WIN32: 2 ERROR_FILE_NOT_FOUND)`.
    kind: &'static str,
    message: &'static str,
}

const FILE_NOT_FOUND: Failure = Failure {
    code: 0x8007_0002,
    kind: "(WIN32: 2 ERROR_FILE_NOT_FOUND)",
    message: "The system cannot find the file specified.",
};
const FILE_EXISTS: Failure =
    Failure { code: 0x8007_0050, kind: "(WIN32: 80 ERROR_FILE_EXISTS)", message: "The file exists." };
const NOT_FOUND: Failure =
    Failure { code: 0xd000_0225, kind: "(NT: 0xc0000225 STATUS_NOT_FOUND)", message: "The object was not found." };
// Not recorded yet: certutil's texts for data that is not Base64 and for a missing argument.
const BAD_DATA: Failure = Failure { code: 0x8009_0005, kind: "(-2146893819 NTE_BAD_DATA)", message: "Bad Data." };
const INVALID_ARG: Failure =
    Failure { code: 0x8007_0057, kind: "(WIN32: 87 ERROR_INVALID_PARAMETER)", message: "The parameter is incorrect." };

pub fn certutil<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut force = false;
    let mut verb = None;
    let mut operands = Vec::new();
    for arg in split_program_args(rest) {
        match arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')).map(str::to_ascii_lowercase) {
            Some(s) if s == "f" => force = true,
            Some(s) if verb.is_none() && ["hashfile", "encode", "decode"].contains(&s.as_str()) => verb = Some(s),
            Some(s) if s == "v" || s == "silent" || s == "unicode" => {}
            _ => operands.push(arg),
        }
    }
    match verb.as_deref() {
        Some("hashfile") => hashfile(me, io, &operands),
        Some(v @ ("encode" | "decode")) => convert(me, io, v, &operands, force),
        _ => {
            let arg = split_program_args(rest).into_iter().next().unwrap_or_default();
            me.outln(io, &format!("CertUtil: Unknown arg: {arg}"));
            done(me, INVALID_ARG.code as i32)
        }
    }
}

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, verb: &str, f: &Failure) -> Flow {
    me.outln(io, &format!("CertUtil: -{verb} command FAILED: 0x{:08x} {}", f.code, f.kind));
    me.outln(io, &format!("CertUtil: {}", f.message));
    done(me, f.code as i32)
}

fn hashfile<H: Host>(me: &mut Interpreter<H>, io: &Io, operands: &[String]) -> Flow {
    let Some(file) = operands.first() else { return fail(me, io, "hashfile", &INVALID_ARG) };
    let name = operands.get(1).map_or("SHA1", String::as_str);
    let Some(algorithm) = Algorithm::from_name(name) else { return fail(me, io, "hashfile", &NOT_FOUND) };
    let Ok(data) = me.host.read_file(&me.abs(file)) else { return fail(me, io, "hashfile", &FILE_NOT_FOUND) };
    me.outln(io, &format!("{} hash of {file}:", algorithm.name()));
    me.outln(io, &hex(&algorithm.digest(&data)));
    me.outln(io, "CertUtil: -hashfile command completed successfully.");
    done(me, 0)
}

/// `-encode`: Base64 between certificate lines, 64 characters a line, CRLF; `-decode` reverses
/// it, ignoring any `-----BEGIN …-----`/`-----END …-----` lines.
fn convert<H: Host>(me: &mut Interpreter<H>, io: &Io, verb: &str, operands: &[String], force: bool) -> Flow {
    let [input, output] = operands else { return fail(me, io, verb, &INVALID_ARG) };
    let Ok(data) = me.host.read_file(&me.abs(input)) else { return fail(me, io, verb, &FILE_NOT_FOUND) };
    me.outln(io, &format!("Input Length = {}", data.len()));
    let result = if verb == "encode" {
        let text = base64_encode(&data);
        let mut out = String::from("-----BEGIN CERTIFICATE-----\r\n");
        for line in text.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(line).expect("Base64 is ASCII"));
            out.push_str("\r\n");
        }
        out.push_str("-----END CERTIFICATE-----\r\n");
        out.into_bytes()
    } else {
        let text = String::from_utf8_lossy(&data);
        let body: String = text.lines().filter(|l| !l.trim_start().starts_with("-----")).collect();
        match base64_decode(&body) {
            Some(bytes) => bytes,
            None => return fail(me, io, verb, &BAD_DATA),
        }
    };
    let target = me.abs(output);
    if me.host.metadata(&target).is_some() && !force {
        let what = if verb == "encode" { "EncodeToFile" } else { "DecodeToFile" };
        me.outln(
            io,
            &format!("{what} returned {} 0x{:08x} {}", FILE_EXISTS.message, FILE_EXISTS.code, FILE_EXISTS.kind),
        );
        return fail(me, io, verb, &FILE_EXISTS);
    }
    let written = me.host.create_file(&target, false).and_then(|mut f| f.write_all(&result));
    if written.is_err() {
        return fail(me, io, verb, &INVALID_ARG);
    }
    me.outln(io, &format!("Output Length = {}", result.len()));
    me.outln(io, &format!("CertUtil: -{verb} command completed successfully."));
    done(me, 0)
}
