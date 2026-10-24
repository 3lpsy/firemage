use crate::args::{Cli, Command};
use clap::Parser;

mod apply_names_tests;
mod export_tests;
mod uploads_tests;

#[test]
fn apply_is_the_only_manifest_verb_that_needs_a_server() {
    let cli = Cli::try_parse_from([
        "firemage",
        "manifest",
        "apply",
        "m.toml",
        "--from",
        "build",
        "--quiet",
        "--no-run",
        "--output-dir",
        "out",
        "--timeout",
        "5",
    ])
    .unwrap();
    let Command::Manifest(super::Command::Apply {
        manifest,
        no_run,
        from,
        quiet,
        output_dir,
        timeout,
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(manifest, std::path::Path::new("m.toml"));
    assert!(no_run && quiet);
    assert_eq!(from.as_deref(), Some("build"));
    assert_eq!(output_dir, std::path::Path::new("out"));
    assert_eq!(timeout, 5);
    let cli = Cli::try_parse_from(["firemage", "manifest", "apply", "m.toml"]).unwrap();
    let Command::Manifest(super::Command::Apply {
        output_dir,
        timeout,
        ..
    }) = cli.command
    else {
        panic!()
    };
    assert_eq!(output_dir, std::path::Path::new("outputs"));
    assert_eq!(timeout, 3600);
    let cli =
        Cli::try_parse_from(["firemage", "manifest", "validate", "m.toml", "--print"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Manifest(super::Command::Offline(super::command::Offline::Validate {
            print: true,
            ..
        }))
    ));
    // A download must be pinned; the manifest validator refuses it anyway.
    let unpinned = [
        "firemage",
        "manifest",
        "add",
        "kernel",
        "--name",
        "k",
        "--alias",
        "a",
        "--download",
        "https://x/y",
    ];
    assert!(Cli::try_parse_from(unpinned).is_err());
    // An entry needs a local file or a download; neither used to be accepted until validate.
    let sourceless = [
        "firemage", "manifest", "add", "kernel", "--name", "k", "--alias", "a",
    ];
    assert!(Cli::try_parse_from(sourceless).is_err());
    let sourceless = ["firemage", "manifest", "add", "asset", "--alias", "a"];
    assert!(Cli::try_parse_from(sourceless).is_err());
    let downloaded = [
        "firemage",
        "manifest",
        "add",
        "asset",
        "--alias",
        "a",
        "--filename",
        "f",
        "--download",
        "https://x/y",
        "--sha256",
        "h",
    ];
    assert!(Cli::try_parse_from(downloaded).is_ok());
}

#[test]
fn secret_forms_name_one_value_source_or_a_declaration_file() {
    let parse = |args: &[&str]| {
        let base = ["firemage", "manifest", "add", "-f", "m.toml", "secret"];
        Cli::try_parse_from(base.iter().chain(args)).is_ok()
    };
    assert!(parse(&["s"]));
    assert!(parse(&["s", "--env", "S"]));
    assert!(parse(&["s", "--value-file", "/keys/s"]));
    assert!(parse(&["--file", "common/secrets.toml", "--inline"]));
    assert!(!parse(&[]));
    assert!(!parse(&["s", "--env", "S", "--value-file", "k"]));
    assert!(!parse(&["s", "--file", "common/secrets.toml"]));
    assert!(!parse(&["s", "--inline"]));
}

/// Exported asset files are named from a sanitised alias while the manifest keeps the alias;
/// aliases stored before the 0.23 rule may still hold paths and unicode.
#[tokio::test]
async fn export_names_files_safely_for_legacy_aliases() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let flags = firemage_config::Server {
        data_dir: Some(data.clone()),
        ..Default::default()
    };
    crate::direct::init(flags.clone(), false).await.unwrap();
    let aliases = [
        "configs/app.env",
        "../notes",
        ".hidden",
        "ünïcode",
        "a/b",
        "a_b",
        "web-app",
    ];
    {
        let backend = crate::direct::open_readonly(flags).await.unwrap();
        let direct = backend.direct().unwrap();
        let runtime = direct.runtime();
        for (index, alias) in aliases.into_iter().enumerate() {
            let input = firemage_wire::FileAssetUpload {
                alias: format!("seed-{index}"),
                filename: "f".into(),
            };
            let bytes = alias.as_bytes().to_vec();
            let asset = runtime
                .upload_file_asset(&direct.owner, input, bytes)
                .await
                .unwrap();
            // The upload path refuses these now; seed them as older rows.
            firemage_queries::alias_file_asset(&runtime.db, &direct.owner, &asset.id, alias)
                .await
                .unwrap();
        }
    }
    let out = root.path().join("out");
    super::export::export(&data, &out).await.unwrap();
    let resolved = firemage_manifest::load(&out.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let mut files = std::collections::BTreeMap::new();
    for asset in &resolved.assets {
        let file = asset.file.as_ref().unwrap();
        let path = file.resolve(&out).unwrap();
        assert!(path.starts_with(out.join("assets")), "{}", file.as_str());
        assert_eq!(std::fs::read(path).unwrap(), asset.alias.as_bytes());
        files.insert(asset.alias.as_str(), file.as_str().to_string());
    }
    assert_eq!(files.len(), aliases.len());
    assert_eq!(files["configs/app.env"], "assets/configs_app.env");
    assert_eq!(files["../notes"], "assets/_notes");
    assert_eq!(files[".hidden"], "assets/hidden");
    assert_eq!(files["ünïcode"], "assets/__n__code");
    // `a/b` and `a_b` sanitise alike; the second claimant carries an id suffix.
    assert_ne!(files["a/b"], files["a_b"]);
    assert!(files["a/b"].starts_with("assets/a_b") && files["a_b"].starts_with("assets/a_b"));
    assert_eq!(files["web-app"], "assets/web-app");
    assert!(!out.join("notes").exists());
}

#[tokio::test]
async fn export_and_direct_apply_preserve_every_rule_and_tunnel_route() {
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    crate::direct::init(flags.clone(), false).await.unwrap();
    {
        let backend = crate::direct::open_readonly(flags).await.unwrap();
        let direct = backend.direct().unwrap();
        let runtime = direct.runtime();
        let mut ids = Vec::new();
        for alias in ["package-cache", "database", "udp-relay"] {
            let proxy = if alias == "udp-relay" {
                json!({"url":"socks5://proxy.example:1080","udp":{}})
            } else {
                json!({"url":"http://proxy.example:3128"})
            };
            let input = serde_json::from_value(json!({"alias":alias,"proxy":proxy})).unwrap();
            ids.push(
                runtime
                    .create_upstream_proxy(&direct.owner, input)
                    .await
                    .unwrap()
                    .id,
            );
        }
        let input = serde_json::from_value(json!({
            "alias":"mixed",
            "policy": {
                "http":{"rules":[
                    {"host":"packages.example","websocket":{"idle_timeout_secs":600},"connection":{"route":{"mode":"proxy","proxy":ids[0]}}},
                    {"host":"private.example","allowed_ips":["10.0.0.0/8"],"connection":{"route":{"mode":"direct"}}},
                    {"host":"default.example","connection":{"route":{"mode":"direct"}}}
                ]},
                "tunnels":[{"name":"db","listen_port":15432,"target_host":"database.example","target_port":5432,
                    "connection":{"route":{"mode":"proxy","proxy":ids[1]}}}],
                "socks":[{"transport":"udp","destination":{"kind":"host","host":"dns.example"},
                    "ports":{"first":53,"last":53},
                    "connection":{"route":{"mode":"proxy","proxy":ids[2]},"dns":"server"}}]
            }
        })).unwrap();
        runtime
            .create_egress_policy(&direct.owner, input)
            .await
            .unwrap();
        runtime
            .create_network(
                &direct.owner,
                serde_json::from_value(json!({
                    "name":"socks-net", "subnet":"10.44.0.0/24", "gateway":"10.44.0.1",
                    "policy":{"mode":"firemage-only"}
                }))
                .unwrap(),
            )
            .await
            .unwrap();
        let document = toml::to_string(&json!({
            "version":1,
            "egress_policy_aliases":["mixed"],
            "vm":{
                "name":"socks-client","kind":"job",
                "network":{"network":"socks-net","address":"10.44.0.2","mac":"02:00:00:00:44:02"},
                "rootfs":{"kind":"oci","image":"docker.io/library/alpine:3","size_mib":1024,
                    "connection":{"route":{"mode":"direct"}}},
                "workload":{"command":["/bin/true"]},
                "socks_listener":{"port":1080,"tcp":false,"udp":true}
            }
        }))
        .unwrap();
        backend.import_vm(document, None).await.unwrap();
    }
    let output = root.path().join("export");
    super::export::export(&source, &output).await.unwrap();
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    resolved.validate().unwrap();
    assert_eq!(resolved.upstream_proxies.len(), 3);
    assert!(
        resolved
            .upstream_proxies
            .iter()
            .any(|entry| { entry.alias == "udp-relay" && entry.proxy.udp.is_some() })
    );
    let original = &resolved.egress[0].policy;
    assert_eq!(
        original.proxy_references().into_iter().collect::<Vec<_>>(),
        ["database", "package-cache", "udp-relay"]
    );
    let destination = firemage_config::Server {
        data_dir: Some(root.path().join("destination")),
        ..Default::default()
    };
    crate::direct::init(destination.clone(), false)
        .await
        .unwrap();
    let backend = crate::direct::open_readonly(destination).await.unwrap();
    let direct = backend.direct().unwrap();
    firemage_manifest_apply::apply_credential_bootstrap(
        direct.runtime(),
        &direct.owner,
        &resolved.document(),
    )
    .await
    .unwrap();
    let ids: std::collections::BTreeMap<_, _> = backend
        .catalog_proxies()
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.input.alias, row.id))
        .collect();
    firemage_manifest_apply::apply_credential_policies(
        direct.runtime(),
        &direct.owner,
        &resolved.document(),
    )
    .await
    .unwrap();
    let policies = backend.catalog_policies().await.unwrap();
    assert_eq!(policies.len(), 1);
    let mut restored = policies[0].input.policy.clone();
    restored
        .map_proxy_references(|id| {
            Ok(ids
                .iter()
                .find(|(_, value)| value.as_str() == id)
                .unwrap()
                .0
                .clone())
        })
        .unwrap();
    assert_eq!(&restored, original);
    let exported_vm = &resolved.vms[0].document;
    for network in &resolved.networks {
        direct
            .runtime()
            .create_network(&direct.owner, network.clone())
            .await
            .unwrap();
    }
    let imported = backend
        .import_vm(toml::to_string(exported_vm).unwrap(), None)
        .await
        .unwrap();
    let reexported: firemage_wire::VmConfigDocument =
        toml::from_str(&backend.export_vm(&imported.id).await.unwrap()).unwrap();
    assert_eq!(reexported.vm.socks_listener, exported_vm.vm.socks_listener);
    assert_eq!(reexported.vm.socks_listener.as_ref().unwrap().port, 1080);
    assert!(reexported.vm.socks_listener.as_ref().unwrap().udp);
    assert!(!reexported.vm.socks_listener.as_ref().unwrap().tcp);
    assert_eq!(
        reexported.egress_policy_aliases,
        exported_vm.egress_policy_aliases
    );
    assert_eq!(&*reexported.egress_policy_aliases, ["mixed"]);
}

#[tokio::test]
async fn vault_export_rebinds_sources_and_proxy_aliases_without_exporting_values() {
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let flags = firemage_config::Server {
        data_dir: Some(source.clone()),
        ..Default::default()
    };
    crate::direct::init(flags.clone(), false).await.unwrap();
    let original_provider;
    {
        let backend = crate::direct::open_readonly(flags).await.unwrap();
        let direct = backend.direct().unwrap();
        let runtime = direct.runtime();
        runtime
            .secrets()
            .await
            .unwrap()
            .put(&direct.owner, "bootstrap", "never-export-this-token")
            .await
            .unwrap();
        let doc = serde_json::from_value(json!({"version":1,
            "secrets":["bootstrap", "remote-key"],
            "upstream_proxies":[{"alias":"vault-route","proxy":{"url":"http://127.0.0.1:1"}}],
            "credential_providers":[{"name":"vault","source":{
                "kind":"vault-kv","address":"https://127.0.0.1:2","token_secret":"bootstrap",
                "connection":{"route":{"mode":"proxy","proxy":"vault-route"},"dns":"server"}
            }}],
            "secret_sources":{"remote-key":{"provider":"vault","engine":"v2","mount":"secret","path":"keys","field":"private","version":2}}
        })).unwrap();
        let applied =
            firemage_manifest_apply::apply_credential_bootstrap(runtime, &direct.owner, &doc)
                .await
                .unwrap();
        original_provider = applied.credential_providers[0].id.clone().unwrap();
    }
    let output = root.path().join("export");
    super::export::export(&source, &output).await.unwrap();
    let text = std::fs::read_to_string(output.join("manifest.toml")).unwrap();
    assert!(!text.contains("never-export-this-token"));
    assert!(!text.contains(&original_provider));
    let resolved = firemage_manifest::load(&output.join("manifest.toml"))
        .unwrap()
        .resolve()
        .unwrap();
    let source_entry = resolved
        .secrets
        .iter()
        .find(|row| row.name == "remote-key")
        .unwrap();
    assert!(source_entry.env.is_none() && source_entry.file.is_none());
    assert_eq!(source_entry.source.as_ref().unwrap().provider, "vault");
    let destination = firemage_config::Server {
        data_dir: Some(root.path().join("destination")),
        ..Default::default()
    };
    crate::direct::init(destination.clone(), false)
        .await
        .unwrap();
    let backend = crate::direct::open_readonly(destination).await.unwrap();
    let direct = backend.direct().unwrap();
    let imported_owner = firemage_queries::add_user(
        &direct.runtime().db,
        "imported-owner".into(),
        None,
        true,
        None,
    )
    .await
    .unwrap()
    .id;
    assert_ne!(imported_owner, direct.owner);
    direct
        .runtime()
        .secrets()
        .await
        .unwrap()
        .put(&imported_owner, "bootstrap", "new-local-token")
        .await
        .unwrap();
    let applied = firemage_manifest_apply::apply_credential_bootstrap(
        direct.runtime(),
        &imported_owner,
        &resolved.document(),
    )
    .await
    .unwrap();
    assert_ne!(
        applied.credential_providers[0].id.as_ref().unwrap(),
        &original_provider
    );
    let rows = direct
        .runtime()
        .secrets()
        .await
        .unwrap()
        .list(&imported_owner)
        .await
        .unwrap();
    let remote = rows.iter().find(|row| row.name == "remote-key").unwrap();
    let firemage_wire::SecretSource::VaultKv(source) = &remote.source else {
        panic!("remote source missing")
    };
    assert_eq!(
        Some(&source.provider),
        applied.credential_providers[0].id.as_ref()
    );
    assert_eq!(source.version, Some(2));
}
