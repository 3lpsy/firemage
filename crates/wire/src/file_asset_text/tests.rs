use super::*;

#[test]
fn editable_text_accepts_scripts_and_normalizes_crlf() {
    let plain = editable_text(b"#!/bin/sh\n\techo \x1b[1mok\x0c\n").unwrap();
    assert_eq!(plain.line_endings, LineEndings::Lf);
    assert_eq!(plain.content, "#!/bin/sh\n\techo \x1b[1mok\x0c\n");
    let crlf = editable_text("a = 1\r\nnom = \"résumé\"".as_bytes()).unwrap();
    assert_eq!(crlf.line_endings, LineEndings::Crlf);
    assert_eq!(crlf.content, "a = 1\nnom = \"résumé\"");
    assert_eq!(editable_text(b"").unwrap().line_endings, LineEndings::Lf);
}

#[test]
fn editable_text_refuses_binary_large_and_mixed_content() {
    for (bytes, reason) in [
        (b"a\0b".to_vec(), NotEditable::Binary),
        (b"\x07bell".to_vec(), NotEditable::Binary),
        (vec![0xff, 0xfe], NotEditable::Binary),
        (b"a\r\nb\n".to_vec(), NotEditable::MixedLineEndings),
        (b"a\rb".to_vec(), NotEditable::MixedLineEndings),
        (
            vec![b'x'; TEXT_ASSET_MAX_BYTES as usize + 1],
            NotEditable::TooLarge,
        ),
    ] {
        assert_eq!(editable_text(&bytes), Err(reason));
    }
}

#[test]
fn updates_restore_line_endings_and_refuse_carriage_returns() {
    let update = |content: &str, line_endings| FileAssetTextUpdate {
        content: content.into(),
        line_endings,
    };
    assert_eq!(
        update("a\nb\n", LineEndings::Crlf).encode().unwrap(),
        b"a\r\nb\r\n"
    );
    assert_eq!(update("a\r\nb", LineEndings::Lf).encode().unwrap(), b"a\nb");
    assert!(update("a\rb", LineEndings::Lf).encode().is_err());
    assert!(update("nul\0", LineEndings::Lf).encode().is_err());
    // Converting to CRLF may push a file over the cap.
    let lines = "\n".repeat(TEXT_ASSET_MAX_BYTES as usize / 2 + 1);
    assert!(update(&lines, LineEndings::Lf).encode().is_ok());
    assert!(update(&lines, LineEndings::Crlf).encode().is_err());
}

#[test]
fn update_bodies_reject_unknown_fields() {
    assert!(serde_json::from_str::<FileAssetTextUpdate>(r#"{"content":"a"}"#).is_ok());
    assert!(
        serde_json::from_str::<FileAssetTextUpdate>(r#"{"content":"a","sha256":"x"}"#).is_err()
    );
}
