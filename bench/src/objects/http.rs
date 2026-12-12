use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// Request and response bodies the fixtures accept, matching the Python 64 MiB bound.
pub const MAX_BODY: usize = 64 * 1024 * 1024;
pub const MAX_HEAD: usize = 64 * 1024;
pub const TIMEOUT: Duration = Duration::from_secs(30);

pub type Headers = Vec<(String, String)>;

pub fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Percent-decoding with replacement for invalid UTF-8, as `urllib.parse.unquote` decodes.
pub fn unquote(text: &str, plus_as_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(value)) => {
                output.push(value);
                index += 3;
                continue;
            }
            (b'+', _) if plus_as_space => output.push(b' '),
            (byte, _) => output.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

pub fn read_head(reader: &mut impl BufRead) -> io::Result<Option<(String, Headers)>> {
    let (mut first, mut headers, mut total) = (String::new(), Headers::new(), 0);
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        total += read;
        if read == 0 {
            return if first.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::other("truncated HTTP head"))
            };
        }
        if total > MAX_HEAD {
            return Err(io::Error::other("oversized HTTP head"));
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if first.is_empty() {
            first = line.to_owned();
        } else if line.is_empty() {
            return Ok(Some((first, headers)));
        } else if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
}

pub fn content_length(headers: &Headers) -> io::Result<usize> {
    header(headers, "content-length").map_or(Ok(0), |value| {
        value
            .parse()
            .map_err(|_| io::Error::other("invalid Content-Length"))
    })
}

pub struct Reply {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }
}

fn read_chunked(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or_default(), 16)
            .map_err(|_| io::Error::other("invalid chunk size"))?;
        if body.len() + size > MAX_BODY {
            return Err(io::Error::other("response exceeds fixture budget"));
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..])?;
        let mut end = String::new();
        reader.read_line(&mut end)?;
        if size == 0 {
            return Ok(body);
        }
    }
}

/// One request on a fresh connection; `headers` go out verbatim, followed by Content-Length.
pub fn send(
    address: SocketAddr,
    method: &str,
    target: &str,
    headers: &Headers,
    body: &[u8],
) -> io::Result<Reply> {
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    let mut head = format!("{method} {target} HTTP/1.1\r\n");
    for (name, value) in headers.iter().filter(|(name, _)| {
        !name.eq_ignore_ascii_case("connection") && !name.eq_ignore_ascii_case("content-length")
    }) {
        head += &format!("{name}: {value}\r\n");
    }
    head += &format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    let mut reader = BufReader::new(stream);
    let (first, headers) =
        read_head(&mut reader)?.ok_or_else(|| io::Error::other("empty HTTP response"))?;
    let status = first
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| io::Error::other("invalid status line"))?;
    let body = if method == "HEAD" || status == 204 || status == 304 || status < 200 {
        Vec::new()
    } else if header(&headers, "transfer-encoding")
        .is_some_and(|value| value.eq_ignore_ascii_case("chunked"))
    {
        read_chunked(&mut reader)?
    } else if header(&headers, "content-length").is_some() {
        let length = content_length(&headers)?;
        if length > MAX_BODY {
            return Err(io::Error::other("response exceeds fixture budget"));
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        body
    } else {
        let mut body = Vec::new();
        reader.take(MAX_BODY as u64 + 1).read_to_end(&mut body)?;
        if body.len() > MAX_BODY {
            return Err(io::Error::other("response exceeds fixture budget"));
        }
        body
    };
    Ok(Reply {
        status,
        headers,
        body,
    })
}
