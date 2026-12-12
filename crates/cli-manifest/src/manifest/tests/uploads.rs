#![allow(unsafe_code)]
use firemage_cli_support::backend::Backend;

async fn stored(backend: &Backend, name: &str) -> String {
    let direct = backend.direct().unwrap();
    let vault = direct.runtime().secrets().await.unwrap();
    vault
        .resolve(&direct.owner, name)
        .await
        .unwrap()
        .into_inner()
}

async fn upload(backend: &Backend, dir: &std::path::Path, secrets: &str) -> anyhow::Result<()> {
    std::fs::write(
        dir.join("manifest.toml"),
        format!("version = 1\nsecrets = [{secrets}]\n"),
    )?;
    let resolved = firemage_manifest::load(&dir.join("manifest.toml"))?.resolve()?;
    super::super::uploads::secrets(backend, &resolved).await
}

// The variable name is unique to this test: tests share the process environment.
#[tokio::test]
async fn env_less_secrets_must_exist_before_any_value_is_written() {
    let root = tempfile::tempdir().unwrap();
    let flags = firemage_config::Server {
        data_dir: Some(root.path().join("data")),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    let backend = firemage_cli_support::direct::open_readonly(flags)
        .await
        .unwrap();
    backend.put_secret("kept", "stored".into()).await.unwrap();
    std::fs::write(root.path().join("key"), "file value\n").unwrap();
    unsafe { std::env::set_var("FM_UPLOAD_FRESH", "env value") };
    let declared = r#"{ name = "kept" }, { name = "fresh", env = "FM_UPLOAD_FRESH" }, { name = "keyed", file = "key" }"#;
    upload(&backend, root.path(), declared).await.unwrap();
    assert_eq!(stored(&backend, "kept").await, "stored");
    assert_eq!(stored(&backend, "fresh").await, "env value");
    assert_eq!(stored(&backend, "keyed").await, "file value\n");
    unsafe { std::env::set_var("FM_UPLOAD_FRESH", "changed") };
    let missing =
        r#"{ name = "fresh", env = "FM_UPLOAD_FRESH" }, { name = "absent" }, { name = "gone" }"#;
    let error = upload(&backend, root.path(), missing).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains(r#"must already exist; missing: "absent", "gone"."#),
        "{error}"
    );
    assert_eq!(stored(&backend, "fresh").await, "env value");
}
