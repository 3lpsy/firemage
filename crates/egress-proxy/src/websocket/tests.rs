use super::Handshake;
use hyper::{Request, Response};

fn request() -> Request<()> {
    Request::builder()
        .method("GET")
        .uri("http://example.test/events")
        .header("connection", "keep-alive, Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-protocol", "chat, private-token")
        .header(
            "sec-websocket-extensions",
            "permessage-deflate; client_max_window_bits",
        )
        .body(())
        .unwrap()
}
fn response() -> Response<()> {
    Response::builder()
        .status(101)
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-accept", "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
        .body(())
        .unwrap()
}
#[test]
fn validates_standard_handshake_and_offered_negotiation() {
    let handshake = Handshake::request(&request(), &[]).unwrap();
    let mut response = response();
    response
        .headers_mut()
        .insert("sec-websocket-protocol", "chat".parse().unwrap());
    response.headers_mut().insert(
        "sec-websocket-extensions",
        "permessage-deflate; server_max_window_bits=10"
            .parse()
            .unwrap(),
    );
    handshake.response(&response).unwrap();
}
#[test]
fn rejects_malformed_or_ambiguous_requests() {
    for (name, value) in [
        ("connection", "keep-alive"),
        ("connection", "upgrade, Origin"),
        ("connection", "upgrade, Authorization"),
        ("connection", "upgrade, Sec-WebSocket-Key"),
        ("connection", "upgrade, Host"),
        ("upgrade", "websocket, h2c"),
        ("sec-websocket-version", "12"),
        ("sec-websocket-key", "YWJj"),
        ("content-length", "1"),
        (
            "sec-websocket-extensions",
            "permessage-deflate; a=\"foo bar\"",
        ),
        ("transfer-encoding", "chunked"),
        ("sec-websocket-protocol", "chat,,x"),
        (
            "sec-websocket-extensions",
            "permessage-deflate; a=\"unterminated",
        ),
        ("sec-websocket-extensions", "permessage-deflate; a=1; a=2"),
    ] {
        let mut request = request();
        request.headers_mut().insert(name, value.parse().unwrap());
        assert!(
            Handshake::request(&request, &[]).is_err(),
            "{name}: {value}"
        );
    }
    for name in ["sec-websocket-key", "sec-websocket-version", "upgrade"] {
        let mut request = request();
        let value = request.headers()[name].clone();
        request.headers_mut().append(name, value);
        assert!(Handshake::request(&request, &[]).is_err(), "{name}");
    }
    let mut request = request();
    *request.method_mut() = hyper::Method::POST;
    assert!(Handshake::request(&request, &[]).is_err());
    *request.method_mut() = hyper::Method::GET;
    *request.version_mut() = hyper::Version::HTTP_10;
    assert!(Handshake::request(&request, &[]).is_err());
}
#[test]
fn rejects_unoffered_response_and_bad_accept() {
    let handshake = Handshake::request(&request(), &[]).unwrap();
    for (name, value) in [
        ("sec-websocket-accept", "bad"),
        ("upgrade", "h2c"),
        ("connection", "close"),
        ("sec-websocket-protocol", "unoffered"),
        ("sec-websocket-protocol", "chat, private-token"),
        ("sec-websocket-extensions", "unknown"),
        (
            "sec-websocket-extensions",
            "permessage-deflate, permessage-deflate",
        ),
        ("content-length", "1"),
        ("transfer-encoding", "chunked"),
    ] {
        let mut response = response();
        response.headers_mut().insert(name, value.parse().unwrap());
        assert!(handshake.response(&response).is_err(), "{name}: {value}");
    }
    let mut response = response();
    response.headers_mut().append(
        "sec-websocket-accept",
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=".parse().unwrap(),
    );
    assert!(handshake.response(&response).is_err());
}
#[test]
fn connection_cannot_nominate_injected_or_signed_headers() {
    let mut request = request();
    request
        .headers_mut()
        .insert("connection", "upgrade, x-api-key".parse().unwrap());
    assert!(Handshake::request(&request, &["x-api-key".parse().unwrap()]).is_err());
}

#[tokio::test]
async fn raw_response_limit_handles_informational_heads_and_buffered_payload() {
    use tokio::io::AsyncReadExt;
    let mut response =
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 101 Switching Protocols\r\n\r\n".to_vec();
    response.extend_from_slice(&vec![7; 40000]);
    let mut reader = super::ResponseLimit::new(response.as_slice(), true);
    let mut output = Vec::new();
    reader.read_to_end(&mut output).await.unwrap();
    assert_eq!(output, response);
    for head in [
        format!("HTTP/1.1 101 {}\r\n\r\n", "x".repeat(33000)),
        format!("\r\n\r\nHTTP/1.1 101 {}\r\n\r\n", "x".repeat(33000)),
        "HTTP/1.1 100 Continue\r\n\r\n".repeat(2000),
    ] {
        let mut reader = super::ResponseLimit::new(head.as_bytes(), true);
        assert!(reader.read_to_end(&mut Vec::new()).await.is_err());
    }
}

#[test]
fn parsed_handshake_budget_rejects_large_request_and_response_fields() {
    let mut request = request();
    request
        .headers_mut()
        .insert("x-large", "x".repeat(33000).parse().unwrap());
    assert!(Handshake::request(&request, &[]).is_err());
    request.headers_mut().remove("x-large");
    let handshake = Handshake::request(&request, &[]).unwrap();
    let mut response = response();
    response
        .headers_mut()
        .insert("x-large", "x".repeat(33000).parse().unwrap());
    assert!(handshake.response(&response).is_err());
}
