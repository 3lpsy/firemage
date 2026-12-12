/// Exported files are read back with `${VAR}` interpolation; literal dollars must survive.
#[tokio::test]
async fn export_escapes_dollars_so_literal_templates_round_trip() {
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    let command = ["/bin/sh", "-c", "echo ${HOME} $$ $${X}"];
    {
        let backend = firemage_cli_support::direct::open_readonly(flags)
            .await
            .unwrap();
        let direct = backend.direct().unwrap();
        let input = serde_json::from_value(json!({
            "alias": "literal",
            "policy": {"http": {"rules": [{"host": "api.example.com", "connection": {"route": {"mode": "direct"}}, "headers": {"X-Note": "a${b}"}}]}}
        }))
        .unwrap();
        direct
            .runtime()
            .create_egress_policy(&direct.owner, input)
            .await
            .unwrap();
        let document = toml::to_string(&json!({
            "version": 1,
            "vm": {
                "name": "shell",
                "kind": "job",
                "rootfs": {"kind": "oci", "image": "docker.io/library/alpine:3", "size_mib": 1024, "connection": {"route": {"mode": "direct"}}},
                "workload": {"command": command}
            }
        }))
        .unwrap();
        backend.import_vm(document, None).await.unwrap();
    }
    let output = root.path().join("export");
    super::super::export::export(&source, &output)
        .await
        .unwrap();
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let rule = &resolved.egress[0].policy.http.as_ref().unwrap().rules[0];
    assert_eq!(
        rule.headers["X-Note"],
        firemage_wire::ValueSource::Literal("a${b}".into())
    );
    let workload = resolved.vms[0].document.vm.workload.as_ref().unwrap();
    assert_eq!(
        workload.command.as_deref(),
        Some(&command.map(String::from)[..])
    );
}

#[tokio::test]
async fn export_assigns_distinct_variables_to_secret_names_that_normalize_alike() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    let names = ["api-key", "API-KEY", "Api-key", "api-key-2"];
    {
        let backend = firemage_cli_support::direct::open_readonly(flags)
            .await
            .unwrap();
        let direct = backend.direct().unwrap();
        let store = direct.runtime().secrets().await.unwrap();
        for name in names {
            store
                .put(&direct.owner, name, "not-exported")
                .await
                .unwrap();
        }
    }
    let output = root.path().join("export");
    super::super::export::export(&source, &output)
        .await
        .unwrap();
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    assert_eq!(resolved.secrets.len(), names.len());
    let variables: std::collections::HashSet<_> = resolved
        .secrets
        .iter()
        .map(|secret| secret.env.as_deref().unwrap())
        .collect();
    assert_eq!(variables.len(), names.len());
    for variable in variables {
        firemage_manifest::ensure_env_name(variable).unwrap();
    }
    assert!(
        !std::fs::read_to_string(output.join("manifest.toml"))
            .unwrap()
            .contains("not-exported")
    );
}

#[tokio::test]
async fn export_refuses_duplicate_vm_names_before_writing_any_files() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    {
        let backend = firemage_cli_support::direct::open_readonly(flags)
            .await
            .unwrap();
        for command in ["first", "second"] {
            let spec = serde_json::from_value(serde_json::json!({
                "name":"same-name", "kind":"job",
                "rootfs":{"kind":"oci","image":"docker.io/library/alpine:3","size_mib":1024,"connection":{"route":{"mode":"direct"}}},
                "workload":{"command":["/bin/echo",command]}
            })).unwrap();
            backend.define(spec).await.unwrap();
        }
    }
    let output = root.path().join("export");
    let error = super::super::export::export(&source, &output)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("rename duplicate VMs"));
    assert!(!output.exists());
}

#[tokio::test]
async fn export_keeps_floating_remote_sources_and_secret_references() {
    use firemage_wire::*;
    let root = tempfile::tempdir().unwrap();
    let source_directory = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source_directory.clone()),
        ..Default::default()
    };
    firemage_cli_support::direct::init(flags.clone(), false)
        .await
        .unwrap();
    {
        let backend = firemage_cli_support::direct::open_readonly(flags)
            .await
            .unwrap();
        let direct = backend.direct().unwrap();
        let runtime = direct.runtime();
        runtime
            .secrets()
            .await
            .unwrap()
            .put(&direct.owner, "remote-token", "not-exported")
            .await
            .unwrap();
        for (alias, git) in [
            ("remote-file", None),
            (
                "checkout",
                Some(GitSourceOptions {
                    reference: GitReference::Branch {
                        name: "main".into(),
                    },
                    submodules: true,
                }),
            ),
        ] {
            let asset = runtime
                .assets()
                .upload_file_asset(
                    &direct.owner,
                    FileAssetUpload {
                        alias: alias.into(),
                        filename: "cached".into(),
                    },
                    b"cached bytes".to_vec(),
                )
                .await
                .unwrap();
            let source = RemoteResourceSource {
                url: "https://source.example.test/project?token=retained-query".into(),
                sha256: None,
                connection: OutboundConnection::direct(),
                git,
                resolved_commit: Some("a".repeat(40)),
                auth: AssetSourceAuth {
                    headers: [(
                        "Authorization".into(),
                        AssetHeaderValue {
                            secret: "remote-token".into(),
                            prefix: "Bearer ".into(),
                        },
                    )]
                    .into(),
                    ..Default::default()
                },
            };
            firemage_queries::set_resource_source(
                &runtime.db,
                ResourceSourceKind::FileAsset,
                &asset.id,
                &direct.owner,
                None,
                Some(&source),
            )
            .await
            .unwrap();
        }
    }
    let output = root.path().join("export");
    super::super::export::export(&source_directory, &output)
        .await
        .unwrap();
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    resolved.validate().unwrap();
    for asset in &resolved.assets {
        assert!(asset.file.is_none() && asset.sha256.is_none());
        assert_eq!(
            asset.url.as_deref(),
            Some("https://source.example.test/project?token=retained-query")
        );
        assert_eq!(asset.auth.secret_names(), ["remote-token"]);
    }
    assert!(
        resolved
            .assets
            .iter()
            .find(|asset| asset.alias == "checkout")
            .unwrap()
            .git
            .as_ref()
            .unwrap()
            .submodules
    );
    let manifest = std::fs::read_to_string(output.join("manifest.toml")).unwrap();
    assert!(!manifest.contains("not-exported"));
    assert!(!manifest.contains("resolved_commit"));
}
