use crate::{UploadTarget, render};
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::ManifestBundle;

fn bundle(files: &[(&str, &str)], variables: &[(&str, &str)]) -> ManifestBundle {
    ManifestBundle {
        manifest: "main.toml".into(),
        files: files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), STANDARD.encode(text)))
            .collect(),
        variables: variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        rebuild: false,
    }
}

const MANIFEST: &str = r#"version = 1
networks = [{ file = "common/network.toml" }]
secrets = [{ name = "api-key", env = "API_KEY" }]
assets = [{ alias = "boot", filename = "boot.sh", file = "common/boot.sh" }]
"#;

// File references resolve inside the bundle, variables come from it, secrets stay names.
#[test]
fn renders_references_variables_and_uploads_from_the_bundle_alone() {
    let rendered = render(&bundle(
        &[
            ("main.toml", MANIFEST),
            (
                "common/network.toml",
                "name = \"${NET}\"\nsubnet = \"10.9.0.0/24\"\ngateway = \"10.9.0.1\"\npolicy = { mode = \"firemage-only\" }\n",
            ),
            ("common/boot.sh", "#!/bin/sh\n"),
        ],
        &[("NET", "lan")],
    ))
    .unwrap();
    assert_eq!(rendered.document.networks[0].name, "lan");
    assert_eq!(rendered.document.secrets, vec!["api-key".to_owned()]);
    let [upload] = rendered.uploads.as_slice() else {
        panic!("one upload expected");
    };
    assert_eq!(
        upload.target,
        UploadTarget::Asset {
            alias: "boot".into(),
            filename: "boot.sh".into()
        }
    );
    assert_eq!(upload.bytes, b"#!/bin/sh\n");
}

// A missing variable, a path outside the bundle and an absent manifest are refused.
#[test]
fn refuses_unset_variables_escapes_and_missing_entries() {
    let network = "name = \"${NET}\"\nsubnet = \"10.9.0.0/24\"\ngateway = \"10.9.0.1\"\npolicy = { mode = \"firemage-only\" }\n";
    let files = [("main.toml", MANIFEST), ("common/network.toml", network)];
    assert!(render(&bundle(&files, &[])).is_err());
    assert!(render(&bundle(&[("main.toml", MANIFEST), ("../x", "")], &[])).is_err());
    let mut missing = bundle(&files, &[("NET", "lan")]);
    missing.manifest = "other.toml".into();
    assert!(render(&missing).is_err());
}
