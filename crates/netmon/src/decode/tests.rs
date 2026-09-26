use super::{Decoded, inspect, parse_client_hello, parse_dns, parse_request, qtype_name};
use crate::{
    packet::Proto,
    testutil::{client_hello, dns_message},
};

#[test]
fn client_hello_yields_sni_and_alpn() {
    let bytes = client_hello(Some("api.example.com"), &["h2", "http/1.1"]);
    let hello = parse_client_hello(&bytes).expect("parses");
    assert_eq!(hello.sni.as_deref(), Some("api.example.com"));
    assert_eq!(hello.alpn, vec!["h2", "http/1.1"]);
    let plain = parse_client_hello(&client_hello(None, &[])).expect("no extensions of interest");
    assert_eq!(plain.sni, None);
    assert!(plain.alpn.is_empty());
}

#[test]
fn fragmented_or_truncated_client_hello_is_none() {
    let bytes = client_hello(Some("api.example.com"), &["h2"]);
    for cut in [bytes.len() - 1, bytes.len() - 10, bytes.len() / 2, 5] {
        assert!(parse_client_hello(&bytes[..cut]).is_none(), "cut {cut}");
    }
    assert!(parse_client_hello(b"\x17\x03\x03\x00\x05hello").is_none());
    assert!(parse_client_hello(b"GET / HTTP/1.1").is_none());
}

#[test]
fn dns_query_and_response() {
    let query = parse_dns(&dns_message(0x1234, 0x0100, "example.com", 1, 0)).expect("query");
    assert_eq!(
        (query.id, query.is_response, query.qtype),
        (0x1234, false, 1)
    );
    assert_eq!(query.qname, "example.com");
    let response = parse_dns(&dns_message(0x1234, 0x8183, "example.com", 28, 2)).expect("response");
    assert!(response.is_response);
    assert_eq!((response.rcode, response.answers), (3, 2));
    assert_eq!(qtype_name(28), "AAAA");
    assert_eq!(qtype_name(999), "999");
}

#[test]
fn dns_rejects_bad_labels_and_short_messages() {
    let mut long = dns_message(1, 0x0100, "a", 1, 0);
    long[12] = 64;
    assert!(parse_dns(&long).is_none());
    let mut binary = dns_message(1, 0x0100, "ab", 1, 0);
    binary[13] = 0xff;
    assert!(parse_dns(&binary).is_none());
    assert!(parse_dns(&[0u8; 11]).is_none());
    assert!(parse_dns(&dns_message(1, 0x0100, "example.com", 1, 0)[..20]).is_none());
}

#[test]
fn http_request_line_and_host() {
    let request =
        parse_request(b"GET /index.html HTTP/1.1\r\nUser-Agent: x\r\nHost: example.org\r\n\r\n")
            .expect("parses");
    assert_eq!(
        (request.method.as_str(), request.path.as_str()),
        ("GET", "/index.html")
    );
    assert_eq!(request.host.as_deref(), Some("example.org"));
    let bare = parse_request(b"POST /submit HTTP/1.0\r\n").unwrap();
    assert_eq!(bare.host, None);
    let cut = parse_request(b"HEAD / HTTP/1.").unwrap();
    assert_eq!(cut.method, "HEAD");
    assert!(parse_request(b"HELLO world HTTP/1.1").is_none());
    assert!(parse_request(b"GET / HTTP/2\r\n").is_none());
    assert!(parse_request(b"GET /a b HTTP/1.1").is_none());
}

#[test]
fn inspect_dispatches_by_port_and_prefix() {
    let hello = client_hello(Some("h.example"), &[]);
    assert!(matches!(
        inspect(Proto::Tcp, Some(5000), Some(8443), &hello),
        Some(Decoded::Tls(_))
    ));
    let http = b"GET / HTTP/1.1\r\n";
    assert!(matches!(
        inspect(Proto::Tcp, Some(5000), Some(8080), http),
        Some(Decoded::Http(_))
    ));
    let dns = dns_message(1, 0x0100, "example.com", 1, 0);
    assert!(matches!(
        inspect(Proto::Udp, Some(5000), Some(53), &dns),
        Some(Decoded::Dns(_))
    ));
    let mut tcp_dns = (dns.len() as u16).to_be_bytes().to_vec();
    tcp_dns.extend(&dns);
    assert!(matches!(
        inspect(Proto::Tcp, Some(5000), Some(53), &tcp_dns),
        Some(Decoded::Dns(_))
    ));
    assert_eq!(
        inspect(Proto::Udp, Some(5000), Some(443), b"\xc0quic"),
        Some(Decoded::Quic)
    );
    assert_eq!(inspect(Proto::Udp, Some(5000), Some(5000), b"data"), None);
    assert_eq!(inspect(Proto::Tcp, Some(5000), Some(22), b"SSH-2.0"), None);
    assert_eq!(inspect(Proto::Icmp, None, None, b"ping"), None);
}
