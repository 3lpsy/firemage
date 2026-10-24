use super::label;
use base64::{Engine, engine::general_purpose::STANDARD};
use hyper::header::{HeaderMap, HeaderValue, PROXY_AUTHORIZATION};

fn headers(values: &[&str]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for value in values {
        headers.append(PROXY_AUTHORIZATION, HeaderValue::from_str(value).unwrap());
    }
    headers
}

fn basic(credentials: &str) -> String {
    format!("Basic {}", STANDARD.encode(credentials))
}

#[test]
fn missing_header_or_username_is_unlabelled() {
    assert_eq!(label(&headers(&[])).unwrap(), None);
    assert_eq!(label(&headers(&[&basic(":ignored")])).unwrap(), None);
}

#[test]
fn username_is_the_label_and_the_password_is_ignored() {
    for credentials in ["claude:", "claude:any-password", "claude:a:b"] {
        assert_eq!(
            label(&headers(&[&basic(credentials)])).unwrap().as_deref(),
            Some("claude"),
            "{credentials}"
        );
    }
    let lower = format!("basic {}", STANDARD.encode("codex-2:x"));
    assert_eq!(
        label(&headers(&[&lower])).unwrap().as_deref(),
        Some("codex-2")
    );
}

#[test]
fn malformed_headers_and_invalid_labels_are_denied() {
    let long = format!("{}:", "a".repeat(33));
    for value in [
        basic("Claude:"),
        basic("-claude:"),
        basic("cla ude:"),
        basic(&long),
        basic("claude"),
        "Bearer token".into(),
        "Basic".into(),
        "Basic not-base64!".into(),
        format!("Basic {}", STANDARD.encode([0xff, b':'])),
    ] {
        assert!(label(&headers(&[&value])).is_err(), "{value}");
    }
    let claude = basic("claude:");
    assert!(label(&headers(&[&claude, &claude])).is_err());
}
