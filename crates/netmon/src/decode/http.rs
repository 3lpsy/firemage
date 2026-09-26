//! Plaintext HTTP/1.x request line and Host header.
use super::cursor::ascii_string;

const METHODS: [&str; 9] = [
    "GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS", "PATCH", "CONNECT", "TRACE",
];
const MAX_PATH: usize = 512;
const MAX_HOST: usize = 253;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub host: Option<String>,
}

/// Parses `METHOD SP target SP HTTP/1.x` plus a Host header if it is in the payload.
pub fn parse_request(payload: &[u8]) -> Option<HttpRequest> {
    let mut lines = payload
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let mut words = lines
        .next()?
        .split(|&b| b == b' ')
        .filter(|w| !w.is_empty());
    let method = std::str::from_utf8(words.next()?).ok()?;
    if !METHODS.contains(&method) {
        return None;
    }
    let target = words.next()?;
    let version = words.next()?;
    if !version.starts_with(b"HTTP/1.") || words.next().is_some() {
        return None;
    }
    let path = ascii_string(&target[..target.len().min(MAX_PATH)], MAX_PATH)?;
    let host = lines
        .take_while(|l| !l.is_empty())
        .find_map(|line| {
            let (name, value) = split_header(line)?;
            name.eq_ignore_ascii_case(b"host").then_some(value)
        })
        .and_then(|value| ascii_string(value, MAX_HOST));
    Some(HttpRequest {
        method: method.to_string(),
        path,
        host,
    })
}

fn split_header(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = line.iter().position(|&b| b == b':')?;
    let value = line[colon + 1..].trim_ascii();
    Some((&line[..colon], value))
}
