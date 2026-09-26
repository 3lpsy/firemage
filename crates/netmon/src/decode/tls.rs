//! TLS ClientHello: server name and ALPN list.
use super::cursor::{Cursor, ascii_string};

const RECORD_HANDSHAKE: u8 = 0x16;
const HANDSHAKE_CLIENT_HELLO: u8 = 0x01;
const EXT_SERVER_NAME: u16 = 0;
const EXT_ALPN: u16 = 16;
const MAX_ALPN: usize = 8;
const MAX_NAME: usize = 253;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientHello {
    pub sni: Option<String>,
    pub alpn: Vec<String>,
}

/// Parses a complete ClientHello at the start of `payload`; a hello that does not fit
/// in the payload (split records or a truncated read) yields `None`.
pub fn parse_client_hello(payload: &[u8]) -> Option<ClientHello> {
    let mut c = Cursor::new(payload);
    if c.u8()? != RECORD_HANDSHAKE || c.u8()? != 3 {
        return None;
    }
    c.u8()?;
    let record_len = usize::from(c.u16()?);
    if c.remaining() < record_len || c.u8()? != HANDSHAKE_CLIENT_HELLO {
        return None;
    }
    let hello_len = c.u24()?;
    if hello_len + 4 > record_len {
        return None;
    }
    let mut h = Cursor::new(c.take(hello_len)?);
    h.skip(2 + 32)?;
    let session_len = usize::from(h.u8()?);
    h.skip(session_len)?;
    let ciphers_len = usize::from(h.u16()?);
    h.skip(ciphers_len)?;
    let compression_len = usize::from(h.u8()?);
    h.skip(compression_len)?;
    let mut hello = ClientHello::default();
    if h.remaining() == 0 {
        return Some(hello);
    }
    let extensions_len = usize::from(h.u16()?);
    let mut e = Cursor::new(h.take(extensions_len)?);
    while e.remaining() > 0 {
        let kind = e.u16()?;
        let len = usize::from(e.u16()?);
        let data = e.take(len)?;
        match kind {
            EXT_SERVER_NAME => hello.sni = server_name(data),
            EXT_ALPN => hello.alpn = alpn(data),
            _ => {}
        }
    }
    Some(hello)
}

fn server_name(data: &[u8]) -> Option<String> {
    let mut c = Cursor::new(data);
    let list_len = usize::from(c.u16()?);
    let mut l = Cursor::new(c.take(list_len)?);
    while l.remaining() > 0 {
        let kind = l.u8()?;
        let len = usize::from(l.u16()?);
        let name = l.take(len)?;
        if kind == 0 {
            return ascii_string(name, MAX_NAME);
        }
    }
    None
}

fn alpn(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut c = Cursor::new(data);
    let Some(list_len) = c.u16() else {
        return out;
    };
    let Some(list) = c.take(usize::from(list_len)) else {
        return out;
    };
    let mut l = Cursor::new(list);
    while out.len() < MAX_ALPN {
        let Some(len) = l.u8() else { break };
        let Some(id) = l.take(usize::from(len)) else {
            break;
        };
        if let Some(id) = ascii_string(id, 255) {
            out.push(id);
        }
    }
    out
}
