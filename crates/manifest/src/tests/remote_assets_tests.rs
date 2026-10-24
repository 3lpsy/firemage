use crate::{Loaded, parse};

#[test]
fn portable_sources_keep_auth_git_and_floating_url_settings() {
    let text = r#"
version = 1
secrets = [{name = "token"}, {name = "aws-key"}, {name = "aws-secret"}]
[[assets]]
alias = "checkout"
url = "https://git.example.test/project.git"
connection = { route = { mode = "direct" } }
git = { reference = { kind = "tag", name = "v1" }, submodules = true }
auth = { headers = { Authorization = { secret = "token", prefix = "Bearer " } } }
[[assets]]
alias = "config"
filename = "app.env"
url = "https://objects.example.test/app.env"
connection = { route = { mode = "direct" } }
auth = { headers = { "X-Token" = { secret = "token" } }, sigv4 = { region = "us-east-1", service = "s3", access_key_secret = "aws-key", secret_key_secret = "aws-secret" } }
"#;
    let directory = tempfile::tempdir().unwrap();
    let loaded = Loaded {
        manifest: parse(text).unwrap(),
        base: directory.path().into(),
    };
    let resolved = loaded.resolve().unwrap();
    resolved.validate().unwrap();
    let document = resolved.document();
    assert!(document.assets.iter().all(|asset| asset.sha256.is_none()));
    assert!(document.assets[0].filename.is_none());
    assert_eq!(
        document.assets[1].auth.sigv4.as_ref().unwrap().service,
        "s3"
    );
    assert!(resolved.plan().unwrap().uploads.is_empty());
    let reloaded = Loaded {
        manifest: parse(&loaded.manifest.to_toml().unwrap()).unwrap(),
        base: directory.path().into(),
    }
    .resolve()
    .unwrap();
    assert_eq!(
        serde_json::to_value(document).unwrap(),
        serde_json::to_value(reloaded.document()).unwrap()
    );
}

#[test]
fn local_files_reject_git_and_remote_auth_metadata() {
    let directory = tempfile::tempdir().unwrap();
    for option in [
        "git = { submodules = true }",
        "auth = { headers = { Authorization = { secret = \"token\" } } }",
    ] {
        let text = format!(
            "version = 1\nsecrets = [{{name = \"token\"}}]\n[[assets]]\nalias = \"file\"\nfilename = \"file\"\nfile = \"file\"\n{option}\n"
        );
        let loaded = Loaded {
            manifest: parse(&text).unwrap(),
            base: directory.path().into(),
        };
        assert!(loaded.resolve().unwrap().validate().is_err());
    }
}
