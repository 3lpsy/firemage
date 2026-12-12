//! OpenSSH agent binary framing and signing payload builders for the guest probe.

use super::dispatch::text;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

const MAX_MESSAGE: usize = 256 * 1024;

pub(super) fn connect(socket: &Path) -> Result<UnixStream, String> {
    let stream = UnixStream::connect(socket).map_err(text)?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(text)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(text)?;
    Ok(stream)
}

pub(super) fn exchange(stream: &mut UnixStream, packet: &[u8]) -> Result<Vec<u8>, String> {
    let length = u32::try_from(packet.len()).map_err(text)?;
    stream.write_all(&length.to_be_bytes()).map_err(text)?;
    stream.write_all(packet).map_err(text)?;
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).map_err(text)?;
    let reply_len = u32::from_be_bytes(header) as usize;
    if reply_len == 0 || reply_len > MAX_MESSAGE {
        return Err(format!("invalid agent reply length {reply_len}"));
    }
    let mut reply = vec![0u8; reply_len];
    stream.read_exact(&mut reply).map_err(text)?;
    Ok(reply)
}

pub(super) fn session_bind(host_key: &[u8], session_id: &[u8], host_sig: &[u8]) -> Vec<u8> {
    let mut out = vec![27];
    for field in [
        b"session-bind@openssh.com".as_slice(),
        host_key,
        session_id,
        host_sig,
    ] {
        write_string(&mut out, field);
    }
    out.push(0);
    out
}

pub(super) fn auth_payload(
    session_id: &[u8],
    user: &str,
    key: &[u8],
    bound_host: Option<&[u8]>,
) -> Vec<u8> {
    let mut out = Vec::new();
    write_string(&mut out, session_id);
    out.push(50);
    write_string(&mut out, user.as_bytes());
    write_string(&mut out, b"ssh-connection");
    write_string(
        &mut out,
        if bound_host.is_some() {
            b"publickey-hostbound-v00@openssh.com"
        } else {
            b"publickey"
        },
    );
    out.push(1);
    write_string(&mut out, b"ssh-ed25519");
    write_string(&mut out, key);
    if let Some(host) = bound_host {
        write_string(&mut out, host);
    }
    out
}

pub(super) fn sshsig_payload(namespace: &str, digest: &[u8]) -> Vec<u8> {
    let mut out = b"SSHSIG".to_vec();
    write_string(&mut out, namespace.as_bytes());
    write_string(&mut out, b"");
    write_string(&mut out, b"sha512");
    write_string(&mut out, digest);
    out
}

pub(super) fn sign_request(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = vec![13];
    write_string(&mut out, key);
    write_string(&mut out, data);
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

pub(super) fn read_byte(cursor: &mut &[u8]) -> Result<u8, String> {
    let (&byte, rest) = cursor.split_first().ok_or("truncated agent reply")?;
    *cursor = rest;
    Ok(byte)
}

pub(super) fn read_u32(cursor: &mut &[u8]) -> Result<u32, String> {
    if cursor.len() < 4 {
        return Err("truncated agent u32".into());
    }
    let (head, rest) = cursor.split_at(4);
    *cursor = rest;
    Ok(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
}

pub(super) fn read_string<'a>(cursor: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let length = read_u32(cursor)? as usize;
    if cursor.len() < length {
        return Err("truncated agent string".into());
    }
    let (head, rest) = cursor.split_at(length);
    *cursor = rest;
    Ok(head)
}

fn write_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}
