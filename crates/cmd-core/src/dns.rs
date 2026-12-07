//! DNS messages (RFC 1035): a standard query for one name and type, and the parts of an answer
//! `NSLOOKUP` shows. Only the wire format lives here; the host sends and receives the datagrams.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Record types (RFC 1035 §3.2.2, RFC 3596).
pub const A: u16 = 1;
pub const CNAME: u16 = 5;
pub const PTR: u16 = 12;
pub const AAAA: u16 = 28;

/// Response codes (RFC 1035 §4.1.1).
pub const NXDOMAIN: u8 = 3;

/// The data of a resource record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    Address(IpAddr),
    /// A CNAME or PTR target.
    Name(String),
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub kind: u16,
    pub data: Data,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub id: u16,
    pub authoritative: bool,
    pub rcode: u8,
    pub answers: Vec<Record>,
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

/// Reads an answer; `None` when it is not a well-formed DNS message.
pub fn parse(m: &[u8]) -> Option<Response> {
    let id = u16_at(m, 0)?;
    let flags = u16_at(m, 2)?;
    let (qd, an) = (u16_at(m, 4)?, u16_at(m, 6)?);
    let mut i = 12;
    for _ in 0..qd {
        i = name_at(m, i)?.1 + 4;
    }
    let mut answers = Vec::new();
    for _ in 0..an {
        let (name, after) = name_at(m, i)?;
        let kind = u16_at(m, after)?;
        let len = u16_at(m, after + 8)? as usize;
        let rdata = after + 10;
        let bytes = m.get(rdata..rdata + len)?;
        let data = match (kind, len) {
            (A, 4) => Data::Address(IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))),
            (AAAA, 16) => {
                let o: [u8; 16] = bytes.try_into().ok()?;
                Data::Address(IpAddr::V6(Ipv6Addr::from(o)))
            }
            (CNAME | PTR, _) => Data::Name(name_at(m, rdata)?.0),
            _ => Data::Other,
        };
        answers.push(Record { name, kind, data });
        i = rdata + len;
    }
    Some(Response { id, authoritative: flags & 0x0400 != 0, rcode: (flags & 0x000F) as u8, answers })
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
            Record { name: "www.example.com".into(), kind: CNAME, data: Data::Name("example.com".into()) }
        );
        assert_eq!(r.answers[1].data, Data::Address("93.184.215.14".parse().unwrap()));
        assert_eq!(parse(&m[..5]), None);
    }
}
