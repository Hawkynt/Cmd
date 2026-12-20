//! DNS messages (RFC 1035): a standard query for one name and type, and the records of an answer
//! `NSLOOKUP` shows (RFC 1035 §3.3, SRV of RFC 2782, AAAA of RFC 3596). Only the wire format lives
//! here; the host sends and receives the datagrams.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Record types (RFC 1035 §3.2.2, RFC 3596, RFC 2782).
pub const A: u16 = 1;
pub const NS: u16 = 2;
pub const CNAME: u16 = 5;
pub const SOA: u16 = 6;
pub const PTR: u16 = 12;
pub const MX: u16 = 15;
pub const TXT: u16 = 16;
pub const AAAA: u16 = 28;
pub const SRV: u16 = 33;
/// QTYPE `*` (RFC 1035 §3.2.3).
pub const ANY: u16 = 255;

/// A record type by its mnemonic (`MX`, `aaaa`), as `NSLOOKUP -type=` names it.
pub fn type_by_name(name: &str) -> Option<u16> {
    Some(match name.to_ascii_uppercase().as_str() {
        "A" => A,
        "NS" => NS,
        "CNAME" => CNAME,
        "SOA" => SOA,
        "PTR" => PTR,
        "MX" => MX,
        "TXT" => TXT,
        "AAAA" => AAAA,
        "SRV" => SRV,
        "ANY" => ANY,
        _ => return None,
    })
}

/// A record type's mnemonic; `?` for one `NSLOOKUP` does not know.
pub fn type_name(kind: u16) -> &'static str {
    match kind {
        A => "A",
        NS => "NS",
        CNAME => "CNAME",
        SOA => "SOA",
        PTR => "PTR",
        MX => "MX",
        TXT => "TXT",
        AAAA => "AAAA",
        SRV => "SRV",
        ANY => "ANY",
        _ => "?",
    }
}

/// Response codes (RFC 1035 §4.1.1).
pub const NXDOMAIN: u8 = 3;

/// The data of a resource record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    Address(IpAddr),
    /// The target of an NS, CNAME or PTR record.
    Name(String),
    Mx {
        preference: u16,
        exchange: String,
    },
    /// The character strings of a TXT record.
    Txt(Vec<String>),
    Soa {
        mname: String,
        rname: String,
        serial: u32,
        refresh: u32,
        retry: u32,
        expire: u32,
        minimum: u32,
    },
    Srv {
        priority: u16,
        weight: u16,
        port: u16,
        target: String,
    },
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub kind: u16,
    pub ttl: u32,
    pub data: Data,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub id: u16,
    pub authoritative: bool,
    pub rcode: u8,
    pub answers: Vec<Record>,
    /// The authority section (an SOA when the name has no record of the type asked for).
    pub authority: Vec<Record>,
    /// The additional section (addresses of the names in the answers).
    pub additional: Vec<Record>,
}

/// A recursive query (RD set) for `name` of type `kind`, class IN.
pub fn query(id: u16, name: &str, kind: u16) -> Vec<u8> {
    let mut m = Vec::with_capacity(32 + name.len());
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&[0x01, 0x00]); // RD
    m.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]); // QDCOUNT 1
    for label in name.trim_end_matches('.').split('.').filter(|l| !l.is_empty()) {
        let bytes = &label.as_bytes()[..label.len().min(63)];
        m.push(bytes.len() as u8);
        m.extend_from_slice(bytes);
    }
    m.push(0);
    m.extend_from_slice(&kind.to_be_bytes());
    m.extend_from_slice(&[0, 1]); // IN
    m
}

/// `1.2.3.4` → `4.3.2.1.in-addr.arpa`; an IPv6 address → its nibbles under `ip6.arpa`.
pub fn reverse_name(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}.in-addr.arpa", o[3], o[2], o[1], o[0])
        }
        IpAddr::V6(v6) => {
            let mut s = String::new();
            for byte in v6.octets().iter().rev() {
                s.push_str(&format!("{:x}.{:x}.", byte & 0xF, byte >> 4));
            }
            s + "ip6.arpa"
        }
    }
}

fn u16_at(m: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*m.get(i)?, *m.get(i + 1)?]))
}

/// A (possibly compressed) name at `i`; the name and the offset after it.
fn name_at(m: &[u8], mut i: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end = None;
    for _ in 0..128 {
        let len = *m.get(i)? as usize;
        match len {
            0 => {
                return Some((labels.join("."), end.unwrap_or(i + 1)));
            }
            l if l & 0xC0 == 0xC0 => {
                end.get_or_insert(i + 2);
                i = (u16_at(m, i)? & 0x3FFF) as usize;
            }
            l => {
                labels.push(String::from_utf8_lossy(m.get(i + 1..i + 1 + l)?).into_owned());
                i += 1 + l;
            }
        }
    }
    None
}

fn u32_at(m: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*m.get(i)?, *m.get(i + 1)?, *m.get(i + 2)?, *m.get(i + 3)?]))
}

/// The data of a record of type `kind` whose RDATA is `m[at..at + len]`.
fn data(m: &[u8], kind: u16, at: usize, len: usize) -> Option<Data> {
    let bytes = m.get(at..at + len)?;
    Some(match (kind, len) {
        (A, 4) => Data::Address(IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))),
        (AAAA, 16) => {
            let o: [u8; 16] = bytes.try_into().ok()?;
            Data::Address(IpAddr::V6(Ipv6Addr::from(o)))
        }
        (NS | CNAME | PTR, _) => Data::Name(name_at(m, at)?.0),
        (MX, _) => Data::Mx { preference: u16_at(m, at)?, exchange: name_at(m, at + 2)?.0 },
        (TXT, _) => {
            let mut strings = Vec::new();
            let mut i = 0;
            while i < len {
                let n = bytes[i] as usize;
                strings.push(String::from_utf8_lossy(bytes.get(i + 1..i + 1 + n)?).into_owned());
                i += 1 + n;
            }
            Data::Txt(strings)
        }
        (SOA, _) => {
            let (mname, after) = name_at(m, at)?;
            let (rname, i) = name_at(m, after)?;
            Data::Soa {
                mname,
                rname,
                serial: u32_at(m, i)?,
                refresh: u32_at(m, i + 4)?,
                retry: u32_at(m, i + 8)?,
                expire: u32_at(m, i + 12)?,
                minimum: u32_at(m, i + 16)?,
            }
        }
        (SRV, _) => Data::Srv {
            priority: u16_at(m, at)?,
            weight: u16_at(m, at + 2)?,
            port: u16_at(m, at + 4)?,
            target: name_at(m, at + 6)?.0,
        },
        _ => Data::Other,
    })
}

/// `count` resource records from `i`; the records and the offset after them.
fn records(m: &[u8], mut i: usize, count: u16) -> Option<(Vec<Record>, usize)> {
    let mut out = Vec::new();
    for _ in 0..count {
        let (name, after) = name_at(m, i)?;
        let kind = u16_at(m, after)?;
        let ttl = u32_at(m, after + 4)?;
        let len = u16_at(m, after + 8)? as usize;
        let rdata = after + 10;
        out.push(Record { name, kind, ttl, data: data(m, kind, rdata, len)? });
        i = rdata + len;
    }
    Some((out, i))
}

/// Reads an answer; `None` when it is not a well-formed DNS message.
pub fn parse(m: &[u8]) -> Option<Response> {
    let id = u16_at(m, 0)?;
    let flags = u16_at(m, 2)?;
    let (qd, an, ns, ar) = (u16_at(m, 4)?, u16_at(m, 6)?, u16_at(m, 8)?, u16_at(m, 10)?);
    let mut i = 12;
    for _ in 0..qd {
        i = name_at(m, i)?.1 + 4;
    }
    let (answers, i) = records(m, i, an)?;
    // A truncated authority or additional section still leaves the answers usable.
    let (authority, i) = records(m, i, ns).unwrap_or((Vec::new(), m.len()));
    let additional = records(m, i, ar).map(|r| r.0).unwrap_or_default();
    Some(Response {
        id,
        authoritative: flags & 0x0400 != 0,
        rcode: (flags & 0x000F) as u8,
        answers,
        authority,
        additional,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_laid_out_as_rfc_1035_says() {
        let q = query(0x1234, "example.com.", A);
        assert_eq!(&q[..12], &[0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&q[12..], b"\x07example\x03com\x00\x00\x01\x00\x01");
    }

    #[test]
    fn reverse_names() {
        assert_eq!(reverse_name("192.168.1.10".parse().unwrap()), "10.1.168.192.in-addr.arpa");
        assert!(reverse_name("::1".parse().unwrap()).starts_with("1.0.0.0.0.0"));
    }

    #[test]
    fn an_answer_with_compression_and_a_cname_is_read() {
        // www.example.com CNAME example.com; example.com A 93.184.215.14; AA clear.
        let mut m = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0];
        m.extend_from_slice(b"\x03www\x07example\x03com\x00\x00\x01\x00\x01");
        m.extend_from_slice(&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xC0, 16]);
        m.extend_from_slice(&[0xC0, 16, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, 14]);
        let r = parse(&m).unwrap();
        assert_eq!(r.id, 0x1234);
        assert!(!r.authoritative);
        assert_eq!(r.rcode, 0);
        assert_eq!(
            r.answers[0],
            Record { name: "www.example.com".into(), kind: CNAME, ttl: 60, data: Data::Name("example.com".into()) }
        );
        assert_eq!(r.answers[1].data, Data::Address("93.184.215.14".parse().unwrap()));
        assert_eq!(parse(&m[..5]), None);
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    // Answers of 8.8.8.8, captured on 2026-12-20.
    const MX_: &str = "42428180000100050000000005676d61696c03636f6d00000f0001c00c000f00010000031f0020002804616c74340d676d61696c2d736d74702d696e016c06676f6f676c65c012c00c000f00010000031f0009000a04616c7431c02ec00c000f00010000031f0009001e04616c7433c02ec00c000f00010000031f0009001404616c7432c02ec00c000f00010000031f00040005c02e";
    const TXT: &str = "424281800001000200000000076578616d706c6503636f6d0000100001c00c001000010000012c0021205f6b326e31793476773371746234736b6478396537647874393771726d6d7139c00c001000010000012c000c0b763d73706631202d616c6c";
    const SOA_: &str = "424281800001000100000000076578616d706c6503636f6d0000060001c00c00060001000002c9003207656c6c696f7474026e730a636c6f7564666c617265c01403646e73c034905f1895000027100000096000093a8000000708";
    const SRV_: &str = "4242818000010001000000000c5f786d70702d736572766572045f746370066a6162626572036f72670000210001c00c002100010000003c001a001e001e149507736361726c6574066a6162626572036f726700";
    const NS_: &str = "424281800001000200000000076578616d706c6503636f6d0000020001c00c0002000100005460001807656c6c696f7474026e730a636c6f7564666c617265c014c00c000200010000546000070468657261c031";
    const NX: &str = "424281830001000000010000066e6f7375636807696e76616c696400000f0001000006000100015167004001610c726f6f742d73657276657273036e657400056e73746c640c766572697369676e2d67727303636f6d0078c42aad000007080000038400093a8000015180";

    #[test]
    fn mx_records_with_compressed_exchanges() {
        let r = parse(&hex(MX_)).unwrap();
        assert_eq!(r.answers.len(), 5);
        assert_eq!(r.answers[0].name, "gmail.com");
        assert_eq!(r.answers[0].ttl, 799);
        assert_eq!(r.answers[0].data, Data::Mx { preference: 40, exchange: "alt4.gmail-smtp-in.l.google.com".into() });
        assert_eq!(r.answers[4].data, Data::Mx { preference: 5, exchange: "gmail-smtp-in.l.google.com".into() });
    }

    #[test]
    fn txt_soa_srv_and_ns_records() {
        let txt = parse(&hex(TXT)).unwrap();
        assert_eq!(txt.answers[1].data, Data::Txt(vec!["v=spf1 -all".into()]));
        assert_eq!(txt.answers[0].data, Data::Txt(vec!["_k2n1y4vw3qtb4skdx9e7dxt97qrmmq9".into()]));
        let soa = parse(&hex(SOA_)).unwrap();
        assert_eq!(
            soa.answers[0].data,
            Data::Soa {
                mname: "elliott.ns.cloudflare.com".into(),
                rname: "dns.cloudflare.com".into(),
                serial: 2422151317,
                refresh: 10000,
                retry: 2400,
                expire: 604800,
                minimum: 1800,
            }
        );
        let srv = parse(&hex(SRV_)).unwrap();
        assert_eq!(
            srv.answers[0].data,
            Data::Srv { priority: 30, weight: 30, port: 5269, target: "scarlet.jabber.org".into() }
        );
        let ns = parse(&hex(NS_)).unwrap();
        assert_eq!(ns.answers[0].data, Data::Name("elliott.ns.cloudflare.com".into()));
        assert_eq!(ns.answers[1].data, Data::Name("hera.ns.cloudflare.com".into()));
    }

    #[test]
    fn a_missing_name_comes_with_the_zones_soa_in_the_authority_section() {
        let r = parse(&hex(NX)).unwrap();
        assert_eq!(r.rcode, NXDOMAIN);
        assert!(r.answers.is_empty());
        assert_eq!(r.authority.len(), 1);
        assert_eq!(r.authority[0].kind, SOA);
        assert!(matches!(&r.authority[0].data, Data::Soa { mname, .. } if mname == "a.root-servers.net"));
    }

    #[test]
    fn type_names() {
        assert_eq!(type_by_name("mx"), Some(super::MX));
        assert_eq!(type_by_name("AAAA"), Some(AAAA));
        assert_eq!(type_by_name("bogus"), None);
    }
}
