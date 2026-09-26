//! DNS header and first question; answers are only counted.
use super::cursor::Cursor;

const MAX_NAME: usize = 253;
const MAX_LABEL: usize = 63;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsMessage {
    pub id: u16,
    pub is_response: bool,
    pub qname: String,
    pub qtype: u16,
    pub rcode: u8,
    pub answers: u16,
}

/// Parses a DNS message (without any TCP length prefix); needs at least one question.
pub fn parse_dns(payload: &[u8]) -> Option<DnsMessage> {
    let mut c = Cursor::new(payload);
    let id = c.u16()?;
    let flags = c.u16()?;
    let questions = c.u16()?;
    let answers = c.u16()?;
    c.skip(4)?;
    if questions == 0 {
        return None;
    }
    let qname = name(&mut c)?;
    let qtype = c.u16()?;
    c.u16()?;
    Some(DnsMessage {
        id,
        is_response: flags & 0x8000 != 0,
        qname,
        qtype,
        rcode: (flags & 0x000f) as u8,
        answers,
    })
}

/// Reads labels up to the terminator; a compression pointer ends the name early.
fn name(c: &mut Cursor) -> Option<String> {
    let mut out = String::new();
    loop {
        let len = c.u8()?;
        if len == 0 {
            break;
        }
        if len & 0xc0 == 0xc0 {
            c.u8()?;
            break;
        }
        let len = usize::from(len);
        if len > MAX_LABEL {
            return None;
        }
        let label = c.take(len)?;
        if !label.iter().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(std::str::from_utf8(label).ok()?);
        if out.len() > MAX_NAME {
            return None;
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(out)
}

pub fn qtype_name(qtype: u16) -> String {
    let known = match qtype {
        1 => "A",
        2 => "NS",
        5 => "CNAME",
        6 => "SOA",
        12 => "PTR",
        15 => "MX",
        16 => "TXT",
        28 => "AAAA",
        33 => "SRV",
        64 => "SVCB",
        65 => "HTTPS",
        255 => "ANY",
        _ => return qtype.to_string(),
    };
    known.to_string()
}
