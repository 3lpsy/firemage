use super::syntax::{extensions, single, tokens};
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::{Request, Response, Version, header::HeaderMap};
use sha1::{Digest, Sha1};

pub fn is_attempt(headers: &HeaderMap) -> bool {
    headers.contains_key("upgrade")
        || headers
            .keys()
            .any(|name| name.as_str().starts_with("sec-websocket-"))
        || headers.get_all("connection").iter().any(|value| {
            value.to_str().is_ok_and(|v| {
                v.split(',')
                    .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
            })
        })
}
pub struct Handshake {
    accept: String,
    protocols: Vec<String>,
    extensions: Vec<String>,
}
impl Handshake {
    pub fn request<B>(request: &Request<B>, written: &[hyper::header::HeaderName]) -> Result<Self> {
        ensure_header_budget(
            request.headers(),
            request.method().as_str().len() + request.uri().to_string().len() + 14,
        )?;
        ensure!(
            request.method() == "GET" && request.version() == Version::HTTP_11,
            "WebSocket requires HTTP/1.1 GET"
        );
        let headers = request.headers();
        validate_common(headers, written)?;
        ensure!(
            single(headers, "sec-websocket-version")? == "13",
            "unsupported WebSocket version"
        );
        ensure!(
            !headers.contains_key("sec-websocket-accept"),
            "unexpected WebSocket accept"
        );
        let key = single(headers, "sec-websocket-key")?;
        ensure!(STANDARD.decode(key)?.len() == 16, "invalid WebSocket key");
        let accept = STANDARD.encode(Sha1::digest(format!(
            "{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        )));
        Ok(Self {
            accept,
            protocols: tokens(headers, "sec-websocket-protocol")?,
            extensions: extensions(headers)?,
        })
    }
    pub fn response<B>(&self, response: &Response<B>) -> Result<()> {
        ensure_header_budget(response.headers(), 64)?;
        ensure!(
            response.version() == Version::HTTP_11,
            "invalid WebSocket response version"
        );
        let headers = response.headers();
        ensure!(
            !headers.contains_key("content-length"),
            "WebSocket response framing denied"
        );
        validate_common(headers, &[])?;
        ensure!(
            single(headers, "sec-websocket-accept")? == self.accept,
            "incorrect WebSocket accept"
        );
        ensure!(
            !headers.contains_key("sec-websocket-key")
                && !headers.contains_key("sec-websocket-version"),
            "unexpected WebSocket response header"
        );
        let protocols = tokens(headers, "sec-websocket-protocol")?;
        ensure!(
            protocols.len() <= 1 && protocols.iter().all(|p| self.protocols.contains(p)),
            "unoffered WebSocket protocol"
        );
        let selected = extensions(headers)?;
        let mut seen = std::collections::HashSet::new();
        ensure!(
            selected
                .iter()
                .all(|e| self.extensions.contains(e) && seen.insert(e)),
            "unoffered WebSocket extension"
        );
        Ok(())
    }
}
fn validate_common(headers: &HeaderMap, written: &[hyper::header::HeaderName]) -> Result<()> {
    ensure!(
        single(headers, "upgrade")?.eq_ignore_ascii_case("websocket"),
        "unsupported upgrade protocol"
    );
    let connection = tokens(headers, "connection")?;
    ensure!(
        connection.iter().any(|t| t.eq_ignore_ascii_case("upgrade")),
        "missing Connection upgrade"
    );
    for token in connection {
        let lower = token.to_ascii_lowercase();
        ensure!(
            !lower.starts_with("sec-websocket-")
                && !matches!(
                    lower.as_str(),
                    "host"
                        | "origin"
                        | "authorization"
                        | "cookie"
                        | "proxy-authorization"
                        | "content-length"
                        | "transfer-encoding"
                )
                && !written.iter().any(|h| h.as_str() == lower),
            "unsafe Connection nomination"
        );
    }
    ensure!(
        !headers.contains_key("transfer-encoding"),
        "WebSocket transfer coding denied"
    );
    if headers.contains_key("content-length") {
        ensure!(
            single(headers, "content-length")? == "0",
            "WebSocket body denied"
        );
    }
    Ok(())
}

fn ensure_header_budget(headers: &HeaderMap, start_line: usize) -> Result<()> {
    let length = headers.iter().fold(start_line, |total, (name, value)| {
        total
            .saturating_add(name.as_str().len())
            .saturating_add(value.as_bytes().len())
            .saturating_add(4)
    });
    ensure!(length <= 32768, "WebSocket handshake headers exceed limit");
    Ok(())
}
