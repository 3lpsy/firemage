#![allow(unsafe_code)]
use crate::{Entry, Manifest, SecretEntry, Section, load, parse};

const MANIFEST: &str = r#"
version = 1
secrets = [
  { name = "token", env = "FM_SEC_TOKEN" },
  { file = "common/secrets.toml" },
  { name = "deploy-key", file = "keys/deploy" },
]
"#;

const SECRETS_FILE: &str = r#"
# Declarations shared by several manifests.
secrets = [
  { name = "existing" },
  { name = "relative", file = "relative.pem" },
  { name = "templated", file = "${FM_SEC_KEYS}/agent" },
]
"#;

fn workspace(manifest: &str, secrets: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("common")).unwrap();
    std::fs::write(dir.path().join("manifest.toml"), manifest).unwrap();
    std::fs::write(dir.path().join("common/secrets.toml"), secrets).unwrap();
    dir
}

fn error(dir: &tempfile::TempDir) -> String {
    let result = load(&dir.path().join("manifest.toml"))
        .and_then(|loaded| loaded.resolve())
        .and_then(|resolved| resolved.validate());
    format!("{:#}", result.unwrap_err())
}

// Variable names are unique to this module: tests share the process environment.
#[test]
fn declarations_flatten_in_order_with_value_files_beside_their_declaring_file() {
    let keys = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("FM_SEC_KEYS", keys.path()) };
    let dir = workspace(MANIFEST, SECRETS_FILE);
    let loaded = load(&dir.path().join("manifest.toml")).unwrap();
    let resolved = loaded.resolve().unwrap();
    let base = &loaded.base;
    let file = |path: std::path::PathBuf| Some(path);
    let expected = [
        ("token", Some("FM_SEC_TOKEN"), None),
        ("existing", None, None),
        ("relative", None, file(base.join("common/relative.pem"))),
        ("templated", None, file(keys.path().join("agent"))),
        ("deploy-key", None, file(base.join("keys/deploy"))),
    ];
    let actual: Vec<_> = resolved
        .secrets
        .iter()
        .map(|s| (s.name.as_str(), s.env.as_deref(), s.file.clone()))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(
        resolved.document().secrets,
        ["token", "existing", "relative", "templated", "deploy-key"]
    );
    // An env-less declaration never warns; unset variables and missing files do.
    std::fs::write(keys.path().join("agent"), "key\n").unwrap();
    let warnings = resolved.validate().unwrap();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(warnings[0].contains("FM_SEC_TOKEN") && warnings[1].contains("relative.pem"));
    let written = loaded.manifest.to_toml().unwrap();
    assert!(written.contains("file = \"keys/deploy\"") && written.matches("env =").count() == 1);
    assert_eq!(parse(&written).unwrap().to_toml().unwrap(), written);
}

#[test]
fn malformed_declarations_fail_before_anything_is_read() {
    let nested = "secrets = [{ file = \"other.toml\" }]\n";
    assert!(error(&workspace(MANIFEST, nested)).contains("not file references"));
    let duplicate = "secrets = [{ name = \"token\" }]\n";
    assert!(error(&workspace(MANIFEST, duplicate)).contains("duplicate secret name"));
    let both = "secrets = [{ name = \"x\", env = \"X\", file = \"x\" }]\n";
    assert!(error(&workspace(MANIFEST, both)).contains("env and file are exclusive"));
    let bad_env = "secrets = [{ name = \"x\", env = \"9X\" }]\n";
    assert!(error(&workspace(MANIFEST, bad_env)).contains("environment variable name"));
    let unknown = "secret = []\n";
    assert!(error(&workspace(MANIFEST, unknown)).contains("common/secrets.toml"));
    // A value file referenced as declarations: the error never quotes it, nor reads `${}`.
    let token = error(&workspace(MANIFEST, "t0k3n${FMSECPART}x9\n"));
    assert!(
        token.contains("common/secrets.toml at line 1")
            && !token.contains("t0k3n")
            && !token.contains("FMSECPART"),
        "{token}"
    );
}

#[test]
fn value_files_keep_exact_bytes_and_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let secret = |file: &str| SecretEntry {
        source: None,
        name: "key".into(),
        env: None,
        file: Some(dir.path().join(file)),
    };
    std::fs::write(dir.path().join("key"), "line one\nline two\n").unwrap();
    assert_eq!(
        secret("key").value().unwrap().as_deref(),
        Some("line one\nline two\n")
    );
    std::fs::write(dir.path().join("large"), "s".repeat(65537)).unwrap();
    let large = format!("{:#}", secret("large").value().unwrap_err());
    assert!(
        large.contains("larger than 65536 bytes") && !large.contains("sss"),
        "{large}"
    );
    std::fs::write(dir.path().join("binary"), [0xff, 0xfe]).unwrap();
    assert!(secret("binary").value().is_err());
    std::fs::write(dir.path().join("empty"), "").unwrap();
    assert!(secret("empty").value().is_err());
    assert!(secret("missing").value().is_err());
    // A FIFO, or a link to one, is refused before it is opened instead of blocking.
    let fifo = dir.path().join("fifo");
    let path = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink(&fifo, dir.path().join("fifo-link")).unwrap();
    for special in ["fifo", "fifo-link"] {
        let message = format!("{:#}", secret(special).value().unwrap_err());
        assert!(message.contains("not a regular file"), "{message}");
    }
    let existing = SecretEntry {
        file: None,
        ..secret("key")
    };
    assert_eq!(existing.value().unwrap(), None);
}

#[test]
fn edits_key_secret_files_by_path() {
    let mut manifest: Manifest = parse(MANIFEST).unwrap();
    let reference = || Entry::File {
        file: crate::RelPath::new("common/secrets.toml").unwrap(),
    };
    assert!(manifest.add_secret(reference()).is_err());
    manifest
        .remove(Section::Secrets, "common/secrets.toml")
        .unwrap();
    manifest.add_secret(reference()).unwrap();
    manifest.remove(Section::Secrets, "deploy-key").unwrap();
    assert_eq!(manifest.secrets.len(), 2);
}

#[test]
fn remote_source_roundtrips_without_local_values_and_rejects_mixed_sources() {
    let text = r#"
version = 1
[[secrets]]
name = "remote-token"
source = { provider = "vault", engine = "v2", mount = "secret", path = "application", field = "token", version = 3 }
"#;
    let dir = workspace(text, "");
    let loaded = load(&dir.path().join("manifest.toml")).unwrap();
    let resolved = loaded.resolve().unwrap();
    assert!(resolved.validate().unwrap().is_empty());
    assert_eq!(resolved.secrets[0].value().unwrap(), None);
    let document = resolved.document();
    assert_eq!(document.secret_sources["remote-token"].version, Some(3));
    assert_eq!(document.secret_sources["remote-token"].provider, "vault");
    let written = loaded.manifest.to_toml().unwrap();
    assert_eq!(parse(&written).unwrap().to_toml().unwrap(), written);
    for local in ["env = \"TOKEN\"", "file = \"token\""] {
        let mixed = format!("{text}\n{local}\n");
        assert!(error(&workspace(&mixed, "")).contains("cannot have a local"));
    }
}
