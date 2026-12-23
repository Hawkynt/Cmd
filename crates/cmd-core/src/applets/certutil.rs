//! `CERTUTIL -hashfile|-encode|-decode|-encodehex|-decodehex|-urlcache` (cmd only): the verbs batch
//! files use certutil for. Texts, formats and ERRORLEVELs (HRESULTs) recorded from Windows'
//! `certutil.exe` (spec §7); the usage is our own wording.

use super::done;
use crate::argv::split_program_args;
use crate::digest::{Algorithm, base64_decode, base64_encode, hex};
use crate::host::{DownloadError, Host};
use crate::interp::{Flow, Interpreter, Io};

/// An HRESULT with the texts certutil prints for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure {
    code: u32,
    /// What the code is, after the hex: `(WIN32: 2 ERROR_FILE_NOT_FOUND)`.
    kind: String,
    message: String,
}

impl Failure {
    fn new(code: u32, kind: &str, message: &str) -> Self {
        Self { code, kind: format!("({kind})"), message: message.into() }
    }

    fn file_not_found() -> Self {
        Self::new(0x8007_0002, "WIN32: 2 ERROR_FILE_NOT_FOUND", "The system cannot find the file specified.")
    }

    fn path_not_found() -> Self {
        Self::new(0x8007_0003, "WIN32: 3 ERROR_PATH_NOT_FOUND", "The system cannot find the path specified.")
    }

    fn invalid_data() -> Self {
        Self::new(0x8007_000d, "WIN32: 13 ERROR_INVALID_DATA", "The data is invalid.")
    }

    fn not_supported() -> Self {
        Self::new(0x8007_0032, "WIN32: 50 ERROR_NOT_SUPPORTED", "The request is not supported.")
    }

    fn file_exists() -> Self {
        Self::new(0x8007_0050, "WIN32: 80 ERROR_FILE_EXISTS", "The file exists.")
    }

    fn invalid_parameter() -> Self {
        Self::new(0x8007_0057, "WIN32: 87 ERROR_INVALID_PARAMETER", "The parameter is incorrect.")
    }

    fn file_invalid() -> Self {
        Self::new(
            0x8007_03ee,
            "WIN32: 1006 ERROR_FILE_INVALID",
            "The volume for a file has been externally altered so that the opened file is no longer valid.",
        )
    }

    fn no_algorithm() -> Self {
        Self::new(0xd000_0225, "NT: 0xc0000225 STATUS_NOT_FOUND", "The object was not found.")
    }

    /// An HTTP status, named as in `winerror.h`.
    fn http(status: u16) -> Self {
        let (name, text) = match status {
            400 => ("BAD_REQUEST", "Bad request"),
            401 => ("DENIED", "Unauthorized"),
            402 => ("PAYMENT_REQ", "Payment required"),
            403 => ("FORBIDDEN", "Forbidden"),
            404 => ("NOT_FOUND", "Not found"),
            405 => ("BAD_METHOD", "Method not allowed"),
            406 => ("NONE_ACCEPTABLE", "Not acceptable"),
            407 => ("PROXY_AUTH_REQ", "Proxy authentication required"),
            408 => ("REQUEST_TIMEOUT", "Request timeout"),
            410 => ("GONE", "Gone"),
            500 => ("SERVER_ERROR", "Internal server error"),
            501 => ("NOT_SUPPORTED", "Not implemented"),
            502 => ("BAD_GATEWAY", "Bad gateway"),
            503 => ("SERVICE_UNAVAIL", "Service unavailable"),
            504 => ("GATEWAY_TIMEOUT", "Gateway timeout"),
            _ => ("UNEXPECTED", "Unexpected HTTP status"),
        };
        let code = 0x8019_0000 | u32::from(status);
        Self::new(code, &format!("{} HTTP_E_STATUS_{name}", code as i32), &format!("{text} ({status})."))
    }

    fn download(error: DownloadError) -> Self {
        match error {
            DownloadError::UnknownHost => Self::new(
                0x8007_2ee7,
                "WinHttp: 12007 ERROR_WINHTTP_NAME_NOT_RESOLVED",
                "The server name or address could not be resolved",
            ),
            DownloadError::NoConnection => Self::new(
                0x8007_2efd,
                "WinHttp: 12029 ERROR_WINHTTP_CANNOT_CONNECT",
                "A connection with the server could not be established",
            ),
            DownloadError::Status(status) => Self::http(status),
            DownloadError::NoTool => Self::not_supported(),
            // Not recorded: winerror.h's text for an answer that makes no sense.
            DownloadError::Other => Self::new(
                0x8007_2f78,
                "WinHttp: 12152 ERROR_WINHTTP_INVALID_SERVER_RESPONSE",
                "The server returned an invalid or unrecognized response",
            ),
        }
    }

    /// `The file exists. 0x80070050 (WIN32: 80 ERROR_FILE_EXISTS)`, behind the step that failed.
    fn detail(&self, step: &str) -> String {
        format!("{step} returned {} 0x{:08x} {}", self.message, self.code, self.kind)
    }
}

/// A verb: its name as certutil spells it, how many operands it takes, and its usage.
struct Verb {
    name: &'static str,
    least: usize,
    most: usize,
    operands: &'static str,
    summary: &'static str,
}

const VERBS: [Verb; 6] = [
    Verb {
        name: "hashfile",
        least: 1,
        most: 2,
        operands: "InFile [HashAlgorithm]",
        summary: "Prints the hash of a file: MD2, MD4, MD5, SHA1, SHA256, SHA384 or SHA512.",
    },
    Verb { name: "encode", least: 2, most: 2, operands: "InFile OutFile", summary: "Writes a file as Base64." },
    Verb { name: "decode", least: 2, most: 2, operands: "InFile OutFile", summary: "Reads a file of Base64." },
    Verb {
        name: "encodehex",
        least: 2,
        most: 3,
        operands: "InFile OutFile [type]",
        summary: "Writes a file as hexadecimal numbers.",
    },
    Verb {
        name: "decodehex",
        least: 2,
        most: 4,
        operands: "InFile OutFile [type]",
        summary: "Reads a file of hexadecimal numbers.",
    },
    Verb { name: "URLCache", least: 0, most: 2, operands: "[URL [OutFile | delete]]", summary: "Downloads a file." },
];

#[derive(Default)]
struct Options {
    force: bool,
    split: bool,
}

pub fn certutil<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut options = Options::default();
    let mut verb: Option<&Verb> = None;
    let mut operands = Vec::new();
    for arg in split_program_args(rest) {
        let Some(switch) = arg.strip_prefix(['-', '/']) else {
            operands.push(arg);
            continue;
        };
        match switch.to_ascii_lowercase().as_str() {
            "f" => options.force = true,
            "split" => options.split = true,
            "v" | "silent" | "unicode" | "gmt" | "seconds" => {}
            name => match VERBS.iter().find(|v| verb.is_none() && v.name.eq_ignore_ascii_case(name)) {
                Some(found) => verb = Some(found),
                None => {
                    me.outln(io, &format!("CertUtil: Unknown arg: {arg}"));
                    return usage(me, io, verb);
                }
            },
        }
    }
    let Some(verb) = verb else {
        // Without a verb certutil dumps a certificate file, or the configuration of a server.
        return match operands.first() {
            None => complete(me, io, "dump"),
            Some(file) if me.host.metadata(&me.abs(file)).is_none() => fail(me, io, "dump", &Failure::file_not_found()),
            Some(_) => fail(me, io, "dump", &Failure::not_supported()),
        };
    };
    let given = operands.len();
    if given < verb.least || given > verb.most {
        let (limit, error) = match given < verb.least {
            true => (format!("at least {}", verb.least), "Missing argument"),
            false => (format!("no more than {}", verb.most), "Too many arguments"),
        };
        me.outln(io, &format!("Expected {limit} args, received {given}"));
        me.outln(io, &format!("CertUtil: {error}"));
        return usage(me, io, Some(verb));
    }
    let result = match verb.name {
        "hashfile" => hashfile(me, io, &operands),
        "URLCache" => url_cache(me, io, &operands, &options),
        name => convert(me, io, name, &operands, options.force),
    };
    match result {
        Ok(()) => complete(me, io, verb.name),
        Err(failure) => fail(me, io, verb.name, &failure),
    }
}

fn complete<H: Host>(me: &mut Interpreter<H>, io: &Io, verb: &str) -> Flow {
    me.outln(io, &format!("CertUtil: -{verb} command completed successfully."));
    done(me, 0)
}

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, verb: &str, f: &Failure) -> Flow {
    me.outln(io, &format!("CertUtil: -{verb} command FAILED: 0x{:08x} {}", f.code, f.kind));
    me.outln(io, &format!("CertUtil: {}", f.message));
    done(me, f.code as i32)
}

fn usage<H: Host>(me: &mut Interpreter<H>, io: &Io, verb: Option<&Verb>) -> Flow {
    me.outln(io, "");
    let shown: Vec<&Verb> = verb.map_or_else(|| VERBS.iter().collect(), |v| vec![v]);
    me.outln(io, "Usage:");
    for v in shown {
        me.outln(io, &format!("  CertUtil [-f] -{} {}", v.name, v.operands));
        me.outln(io, &format!("  {}", v.summary));
    }
    me.outln(io, "");
    done(me, 1)
}

fn hashfile<H: Host>(me: &mut Interpreter<H>, io: &Io, operands: &[String]) -> Result<(), Failure> {
    let file = &operands[0];
    let name = operands.get(1).map_or("SHA1", String::as_str);
    let algorithm = Algorithm::from_name(name).ok_or_else(Failure::no_algorithm)?;
    let data = me.host.read_file(&me.abs(file)).map_err(|_| Failure::file_not_found())?;
    if data.is_empty() {
        return Err(Failure::file_invalid());
    }
    me.outln(io, &format!("{} hash of {file}:", algorithm.name()));
    me.outln(io, &hex(&algorithm.digest(&data)));
    Ok(())
}

/// How `-encodehex` writes: the `CRYPT_STRING_*` constants of `wincrypt.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    kind: u32,
    /// `CRYPT_STRING_NOCRLF`: one line without an end.
    no_break: bool,
    /// `CRYPT_STRING_NOCR`: lines end in LF.
    no_cr: bool,
}

impl Format {
    const NO_BREAK: u32 = 0x4000_0000;
    const NO_CR: u32 = 0x8000_0000;
    const CERTIFICATE: Self = Self { kind: 0, no_break: false, no_cr: false };

    fn parse(text: &str) -> Option<Self> {
        let n = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => text.parse().ok()?,
        };
        let kind = n & !(Self::NO_BREAK | Self::NO_CR);
        Some(Self { kind, no_break: n & Self::NO_BREAK != 0, no_cr: n & Self::NO_CR != 0 })
    }

    fn is_base64(self) -> bool {
        matches!(self.kind, 0 | 1 | 3 | 6 | 7 | 9 | 13)
    }

    /// `data` in this format; `None` when there is no such format.
    fn write(self, data: &[u8]) -> Option<Vec<u8>> {
        let title = match self.kind {
            0 => Some("CERTIFICATE"),
            3 => Some("NEW CERTIFICATE REQUEST"),
            9 => Some("X509 CRL"),
            _ => None,
        };
        let mut lines: Vec<String> = Vec::new();
        match self.kind {
            2 => return Some(data.to_vec()),
            4 | 8 if self.no_break => {
                lines.push(data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
            }
            4 | 5 | 8 | 10 | 11 => {
                let (address, text) = (self.kind >= 10, matches!(self.kind, 5 | 11));
                for (n, row) in data.chunks(16).enumerate() {
                    let prefix = if address { format!("{:04x}\t", n * 16) } else { String::new() };
                    lines.push(prefix + &hex_row(row, text));
                }
            }
            12 => lines.push(hex(data)),
            _ if self.is_base64() => {
                let mut text = base64_encode(data);
                if self.kind == 13 {
                    // CRYPT_STRING_BASE64URI: the URL alphabet without padding (RFC 4648 §5).
                    text = text.trim_end_matches('=').replace('+', "-").replace('/', "_");
                }
                lines.extend(title.map(|t| format!("-----BEGIN {t}-----")));
                lines.extend(text.as_bytes().chunks(64).map(|l| String::from_utf8_lossy(l).into_owned()));
                lines.extend(title.map(|t| format!("-----END {t}-----")));
            }
            _ => return None,
        }
        let end = match self {
            Self { no_break: true, .. } => "",
            Self { no_cr: true, .. } => "\n",
            _ => "\r\n",
        };
        Some(lines.iter().flat_map(|l| [l.as_str(), end]).collect::<String>().into_bytes())
    }
}

/// `00 01 … 07  08 … 0f`, and in a further column the characters.
fn hex_row(row: &[u8], text: bool) -> String {
    let mut line = String::new();
    for (n, byte) in row.iter().enumerate() {
        line.push_str(match n {
            0 => "",
            8 => "  ",
            _ => " ",
        });
        line.push_str(&format!("{byte:02x}"));
    }
    if text {
        line = format!("{line:<51}");
        line.extend(row.iter().map(|&b| if (b' '..=b'~').contains(&b) { b as char } else { '.' }));
    }
    line
}

/// The bytes of hexadecimal text in any of the formats: an address before a tab and the characters
/// after the numbers are passed over. `None` when there is anything else.
fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let mut digits: Vec<u8> = Vec::new();
    for line in text.lines() {
        let line = match line.split_once('\t') {
            Some((address, rest)) if address.len() >= 4 && address.bytes().all(|b| b.is_ascii_hexdigit()) => rest,
            _ => line,
        };
        // The characters stand three blanks behind the numbers.
        let line = line.trim_start().split("   ").next().unwrap_or("");
        for word in line.split_whitespace() {
            digits.extend(word.bytes().map(|b| (b as char).to_digit(16).map(|d| d as u8)).collect::<Option<Vec<_>>>()?);
        }
    }
    // A single digit at the end is dropped.
    let bytes: Vec<u8> = digits.chunks_exact(2).map(|pair| pair[0] << 4 | pair[1]).collect();
    (!bytes.is_empty()).then_some(bytes)
}

/// Base64 with or without its `-----BEGIN …-----` and `-----END …-----` lines.
fn parse_base64(text: &str) -> Option<Vec<u8>> {
    let body: String = text.lines().filter(|l| !l.trim_start().starts_with("-----")).collect();
    base64_decode(&body).filter(|bytes| !bytes.is_empty())
}

/// `-encode`, `-decode`, `-encodehex`, `-decodehex`: a file in another form.
fn convert<H: Host>(
    me: &mut Interpreter<H>,
    io: &Io,
    verb: &str,
    operands: &[String],
    force: bool,
) -> Result<(), Failure> {
    let format = match (operands.get(2), verb) {
        (Some(text), _) => Some(Format::parse(text).ok_or_else(Failure::invalid_parameter)?),
        (None, "encodehex") => Format::parse("11"),
        (None, "encode") => Some(Format::CERTIFICATE),
        _ => None,
    };
    let refuse = |me: &mut Interpreter<H>, step: &str, failure: Failure| {
        me.outln(io, &failure.detail(step));
        Err(failure)
    };
    let Ok(data) = me.host.read_file(&me.abs(&operands[0])) else {
        return refuse(me, "DecodeFile", Failure::file_not_found());
    };
    if data.is_empty() {
        return refuse(me, "DecodeFile", Failure::invalid_data());
    }
    let input = |me: &mut Interpreter<H>| me.outln(io, &format!("Input Length = {}", data.len()));
    let text = || String::from_utf8_lossy(&data);
    let result = match verb {
        "encode" | "encodehex" => {
            input(me);
            match format.and_then(|f| f.write(&data)) {
                Some(result) => result,
                None => return refuse(me, "EncodeToFile", Failure::invalid_parameter()),
            }
        }
        "decode" => match parse_base64(&text()) {
            Some(result) => {
                input(me);
                result
            }
            None => return refuse(me, "DecodeFile", Failure::invalid_data()),
        },
        _ => {
            let result = match format {
                Some(Format { kind: 2, .. }) => Some(data.clone()),
                Some(f) if f.is_base64() => parse_base64(&text().replace('-', "+").replace('_', "/")),
                _ => parse_hex(&text()),
            };
            let result = result.ok_or_else(Failure::invalid_data)?;
            input(me);
            result
        }
    };
    let target = me.abs(&operands[1]);
    if me.host.metadata(&target).is_some() && !force {
        return refuse(me, "EncodeToFile", Failure::file_exists());
    }
    let written = me.host.create_file(&target, false).and_then(|mut f| f.write_all(&result));
    if written.is_err() {
        return refuse(me, "EncodeToFile", Failure::path_not_found());
    }
    me.outln(io, &format!("Output Length = {}", result.len()));
    Ok(())
}

/// `-urlcache [-split] [-f] url [file | delete]`: downloads through the host; nothing is cached, so
/// there is never an entry to list or delete.
fn url_cache<H: Host>(me: &mut Interpreter<H>, io: &Io, operands: &[String], options: &Options) -> Result<(), Failure> {
    let Some(url) = operands.first() else {
        me.outln(io, "WinHttp Cache entries: 0");
        me.outln(io, "");
        return Ok(());
    };
    let target = operands.get(1);
    if target.is_some_and(|t| t.eq_ignore_ascii_case("delete")) {
        me.outln(io, "WinHttp Cache entries deleted: 0");
        me.outln(io, "");
        return Ok(());
    }
    me.outln(io, "****  Online  ****");
    let known = ["http://", "https://", "ftp://"];
    let result = match known.iter().any(|p| url.to_ascii_lowercase().starts_with(p)) {
        true => me.host.download(url).map_err(Failure::download),
        false => Err(Failure::not_supported()),
    };
    let data = match result {
        Ok(data) => data,
        Err(failure) => {
            // Without an answer two empty lines stand where the progress would.
            if failure.code >> 16 != 0x8019 {
                me.outln(io, "");
                me.outln(io, "");
            }
            return Err(failure);
        }
    };
    if options.split && data.len() > SMALL_DOWNLOAD {
        let width = if data.len() > 0xffff { 6 } else { 4 };
        me.outln(io, &format!("  {:0width$x}  ...", 0));
        me.outln(io, &format!("  {:0width$x}", data.len()));
    }
    let named = url.split(['?', '#']).next().and_then(|u| u.rsplit('/').next()).filter(|n| !n.is_empty());
    let file = target.cloned().or_else(|| named.filter(|_| options.split).map(str::to_string));
    let Some(file) = file else {
        for row in data.chunks(16) {
            me.outln(io, &format!("    {}", hex_row(row, true)));
        }
        return Ok(());
    };
    let path = me.abs(&file);
    let written = me.host.create_file(&path, false).and_then(|mut f| f.write_all(&data));
    written.map_err(|_| Failure::path_not_found())
}

/// Up to about this size `-split` shows no progress. Hypothesis: recorded without for 8 bytes and
/// with for 335.
const SMALL_DOWNLOAD: usize = 16;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut data: Vec<u8> = (0..0x21).collect();
        data.extend(b"ABCDEF~\x7f\x80\x81\x82\xff||");
        data
    }

    fn written(kind: &str) -> String {
        String::from_utf8(Format::parse(kind).unwrap().write(&sample()).unwrap()).unwrap()
    }

    #[test]
    fn formats_have_certutils_lengths() {
        for (kind, length) in [
            ("0", 122),
            ("1", 66),
            ("3", 146),
            ("4", 147),
            ("5", 206),
            ("8", 147),
            ("9", 116),
            ("10", 162),
            ("11", 221),
            ("12", 96),
            ("13", 65),
            ("0x40000000", 116),
            ("0x40000001", 64),
            ("0x40000004", 140),
            ("0x40000005", 200),
            ("0x4000000c", 94),
            ("0x8000000c", 95),
        ] {
            assert_eq!(written(kind).len(), length, "type {kind}");
        }
        assert_eq!(Format::parse("14").unwrap().write(b"x"), None);
        assert_eq!(Format::parse("x"), None);
    }

    #[test]
    fn hexadecimal_text_reads_back_in_every_format() {
        for kind in ["4", "5", "8", "10", "11", "12", "0x40000004", "0x4000000c", "0x8000000c"] {
            assert_eq!(parse_hex(&written(kind)), Some(sample()), "type {kind}");
        }
        assert_eq!(parse_hex("41 42 4"), Some(b"AB".to_vec()));
        assert_eq!(parse_hex("414243"), Some(b"ABC".to_vec()));
        assert_eq!((parse_hex("41 zz 43"), parse_hex("41,42,0x43"), parse_hex("!!!")), (None, None, None));
    }

    #[test]
    fn a_status_carries_its_name_and_number() {
        let f = Failure::http(404);
        assert_eq!((f.code as i32, f.message.as_str()), (-2_145_844_844, "Not found (404)."));
        assert_eq!(f.kind, "(-2145844844 HTTP_E_STATUS_NOT_FOUND)");
    }
}
