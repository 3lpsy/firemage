use anyhow::Context;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
};

pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json(&self) -> anyhow::Result<Value> {
        serde_json::from_slice(&self.body).context("request body is not JSON")
    }
}

pub struct Reply {
    pub status: &'static str,
    pub body: Value,
    /// Exit successfully once the reply is flushed, as a guest that powers off at once.
    pub is_final: bool,
}

impl Reply {
    pub fn ok(body: Value) -> Self {
        Self {
            status: "200 OK",
            body,
            is_final: false,
        }
    }
}

/// Answers one request per connection, as the Firecracker API client sends `Connection: close`.
/// A failed connection is logged and dropped, so the stand-in VMM stays up like a real one.
pub fn serve(
    listener: UnixListener,
    mut handle: impl FnMut(Request) -> anyhow::Result<Reply>,
) -> anyhow::Result<std::process::ExitCode> {
    for stream in listener.incoming() {
        match connection(&mut stream?, &mut handle) {
            Ok(true) => std::process::exit(0),
            Ok(false) => {}
            Err(error) => eprintln!("stand-in VMM connection failed: {error:#}"),
        }
    }
    anyhow::bail!("listener closed")
}

/// Serves one request and returns whether its reply was final.
fn connection(
    stream: &mut UnixStream,
    handle: &mut impl FnMut(Request) -> anyhow::Result<Reply>,
) -> anyhow::Result<bool> {
    let Some(request) = read(stream)? else {
        return Ok(false);
    };
    respond(stream, handle(request)?)
}

fn read(stream: &UnixStream) -> anyhow::Result<Option<Request>> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut words = line.split_whitespace();
    let (method, path) = (words.next(), words.next());
    let (method, path) = method.zip(path).context("invalid request line")?;
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().context("invalid Content-Length")?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(Request {
        method: method.into(),
        path: path.into(),
        body,
    }))
}

fn respond(stream: &mut UnixStream, reply: Reply) -> anyhow::Result<bool> {
    let body = reply.body.to_string();
    write!(
        stream,
        "HTTP/1.1 {}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        reply.status,
        body.len()
    )?;
    stream.flush()?;
    Ok(reply.is_final)
}
