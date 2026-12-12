use super::*;

#[test]
fn trailers_cannot_replace_forwarded_identity_or_framing() {
    let mut trailers = HeaderMap::new();
    for (name, value) in [
        ("x-forwarded-for", "10.0.0.1"),
        ("forwarded", "for=trusted"),
        ("host", "different.example"),
        ("content-length", "0"),
        ("authorization", "forged"),
        ("grpc-status", "0"),
        ("x-checksum", "valid"),
    ] {
        trailers.insert(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    clean_trailers(&mut trailers).unwrap();
    assert_eq!(trailers.len(), 2);
    assert_eq!(trailers["grpc-status"], "0");
    assert_eq!(trailers["x-checksum"], "valid");
}
