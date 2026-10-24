use crate::{Len, Redacted, Secret, from_toml, mask_values, redact_url_str, scrub};

const SENTINEL: &str = "sentinel-0123456789abcdef";

#[test]
fn secret_never_formats_and_serializes_transparently() {
    let secret = Secret::from(SENTINEL.to_owned());
    for text in [
        format!("{secret:?}"),
        format!("{secret}"),
        format!("{:?}", Some(&secret)),
    ] {
        assert!(!text.contains(SENTINEL), "{text}");
    }
    assert_eq!(secret.expose(), SENTINEL);
    let text = toml_text(&secret);
    assert_eq!(text, format!("value = \"{SENTINEL}\"\n"));
    #[derive(serde::Deserialize)]
    struct Holder {
        value: Secret<String>,
    }
    let parsed: Holder = from_toml(&text).unwrap();
    assert_eq!(parsed.value.into_inner(), SENTINEL);
    assert_eq!(
        format!("{:?} {:?}", Redacted, Len(7)),
        "<redacted> <7 bytes>"
    );
}

fn toml_text(secret: &Secret<String>) -> String {
    #[derive(serde::Serialize)]
    struct Holder<'a> {
        value: &'a Secret<String>,
    }
    toml::to_string(&Holder { value: secret }).unwrap()
}

#[test]
fn urls_keep_keys_and_hosts_only() {
    let url = format!(
        "https://user:{SENTINEL}@bucket.example.test/key?X-Amz-Signature={SENTINEL}&{SENTINEL}#{SENTINEL}"
    );
    let redacted = redact_url_str(&url);
    assert!(!redacted.contains(SENTINEL), "{redacted}");
    assert!(
        redacted.contains("bucket.example.test/key?X-Amz-Signature=***"),
        "{redacted}"
    );
    assert_eq!(
        redact_url_str("https://example.test/a"),
        "https://example.test/a"
    );
}

#[test]
fn scrub_masks_each_rule() {
    let cases = [
        format!("fetch failed for url (https://h.test/o?sig={SENTINEL}&x-id=GetObject)"),
        format!("proxy http://admin:{SENTINEL}@proxy.test:3128 refused"),
        format!("{{\"url\":\"https://h.test/p#{SENTINEL}\"}}"),
        format!("header Authorization: Bearer {SENTINEL}"),
        format!("authorization=\"BASIC {SENTINEL}==\""),
        format!("token fm_session_{} rejected", "0123456789abcdef0123"),
        format!("invalid type: string \"{SENTINEL}\", expected u64"),
        format!("{{\"error\":\"invalid value: string \\\"{SENTINEL}\\\", expected a\"}}"),
        format!("unknown variant `{SENTINEL}`, expected `a`"),
    ];
    for case in &cases {
        let scrubbed = scrub(case);
        assert!(!scrubbed.contains(SENTINEL), "{scrubbed}");
        assert!(!scrubbed.contains("0123456789abcdef0123"), "{scrubbed}");
    }
    assert_eq!(
        scrub(&cases[0]),
        "fetch failed for url (https://h.test/o?sig=***&x-id=***)"
    );
    assert_eq!(scrub(&cases[5]), "token fm_session_<redacted> rejected");
    // Terminal colour codes end a value instead of being masked with it.
    assert_eq!(
        scrub(&format!("url=https://h.test/o?sig={SENTINEL}\x1b[0m done")),
        "url=https://h.test/o?sig=***\x1b[0m done"
    );
}

#[test]
fn scrub_leaves_plain_text_borrowed() {
    for text in [
        "vm state changed vm=3f2a from=stopped to=running",
        "Basic auth is configured",
        "bearer tokens expire",
        "fm_api_short",
        "see docs/CONFIG.md: section",
        "invalid type: integer `7`, expected a string",
    ] {
        assert!(
            matches!(scrub(text), std::borrow::Cow::Borrowed(_)),
            "{text}"
        );
    }
}

#[test]
fn toml_errors_never_quote_the_document() {
    #[derive(Debug, serde::Deserialize)]
    #[allow(dead_code)]
    struct Settings {
        ttl: u64,
    }
    for text in [
        format!("ttl = \"{SENTINEL}\"\n"),
        format!("ttl = 1\n{SENTINEL}\n"),
        format!("ttl = {SENTINEL}\n"),
    ] {
        let error = from_toml::<Settings>(&text).unwrap_err().to_string();
        assert!(error.starts_with("line "), "{error}");
        assert!(
            !error.contains(SENTINEL) && !error.contains("0123456789"),
            "{error}"
        );
    }
    assert_eq!(
        mask_values("unknown field `listen2`, expected one of `listen`, `data_dir`"),
        "unknown field `listen2`"
    );
    assert_eq!(
        mask_values("invalid type: string \"a\\\"b `c`\", expected u64"),
        "invalid type: string \"…\", expected u64"
    );
}
