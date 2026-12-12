use crate::tests::{Assets, fixture, upload};
use firemage_wire::{FileAssetTextUpdate, LineEndings, NotEditable, TEXT_ASSET_MAX_BYTES};

#[tokio::test]
async fn text_reads_report_editable_content_or_the_reason() {
    let (_directory, runtime, owner, other) = fixture().await;
    let crlf = runtime
        .assets()
        .upload_file_asset(&owner, upload("crlf"), b"a = 1\r\nb = 2\r\n".to_vec())
        .await
        .unwrap();
    let text = runtime
        .assets()
        .file_asset_text(&owner, &crlf.id)
        .await
        .unwrap();
    let editable = text.text.unwrap();
    assert_eq!(editable.content, "a = 1\nb = 2\n");
    assert_eq!(editable.line_endings, LineEndings::Crlf);
    assert_eq!(text.asset.sha256, crlf.sha256);
    for (alias, bytes, reason) in [
        ("binary", vec![0, 1, 2], NotEditable::Binary),
        (
            "large",
            vec![b'a'; TEXT_ASSET_MAX_BYTES as usize + 1],
            NotEditable::TooLarge,
        ),
    ] {
        let asset = runtime
            .assets()
            .upload_file_asset(&owner, upload(alias), bytes)
            .await
            .unwrap();
        let text = runtime
            .assets()
            .file_asset_text(&owner, &asset.id)
            .await
            .unwrap();
        assert_eq!((text.text, text.reason), (None, Some(reason)));
    }
    let error = runtime
        .assets()
        .file_asset_text(&other, &crlf.id)
        .await
        .unwrap_err();
    assert!(error.is::<firemage_queries::NotFound>());
}

#[tokio::test]
async fn edits_need_the_current_digest_and_restore_line_endings() {
    let (_directory, runtime, owner, _) = fixture().await;
    let asset = runtime
        .assets()
        .upload_file_asset(&owner, upload("init"), b"echo one\r\n".to_vec())
        .await
        .unwrap();
    let update = |content: &str| FileAssetTextUpdate {
        content: content.into(),
        line_endings: LineEndings::Crlf,
    };
    let saved = runtime
        .assets()
        .edit_file_asset_text(&owner, &asset.id, &asset.sha256, update("echo two\n"))
        .await
        .unwrap();
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"echo two\r\n"
    );
    assert_ne!(saved.sha256, asset.sha256);
    let stale = runtime
        .assets()
        .edit_file_asset_text(&owner, &asset.id, &asset.sha256, update("echo three\n"))
        .await
        .unwrap_err();
    assert!(stale.is::<firemage_queries::CatalogRevisionConflict>());
    assert!(stale.to_string().contains("changed since it was opened"));
    assert_eq!(
        runtime
            .assets()
            .file_asset_content(&owner, &asset.id)
            .await
            .unwrap(),
        b"echo two\r\n"
    );
    let invalid = runtime
        .assets()
        .edit_file_asset_text(&owner, &asset.id, &saved.sha256, update("nul\0"))
        .await;
    assert!(invalid.is_err());
}
