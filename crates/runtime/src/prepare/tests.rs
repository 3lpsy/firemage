use crate::Runtime;
use firemage_wire::VmSpec;
use serde_json::json;

fn runtime(dir: &std::path::Path, db: firemage_queries::DatabaseConnection) -> Runtime {
    Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(dir.into()),
            allow_trusted_vms: Some(true),
            firecracker: Some("/opt/firecracker".into()),
            jailer: Some("/opt/jailer".into()),
            ..Default::default()
        },
    )
}

#[tokio::test]
async fn launch_plan_resolves_calls_and_commands_without_creating_files() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    firemage_queries::insert_network(
        &db,
        &user.id,
        "lan",
        json!({"name":"lan","subnet":"10.80.0.0/24","gateway":"10.80.0.1"}).to_string(),
    )
    .await
    .unwrap();
    let runtime = runtime(dir.path(), db.clone());
    let spec = json!({
        "name":"planned","vcpus":2,"memory_mib":512,"boot_args":"console=ttyS0",
        "rootfs":{"kind":"oci","image":"example.com/app:1"},"initrd":{"kind":"remote","url":"https://example.com/initrd","sha256":"0000000000000000000000000000000000000000000000000000000000000000"},
        "drives":[{"id":"data","asset":{"kind":"remote","url":"https://example.com/data.img","sha256":"0000000000000000000000000000000000000000000000000000000000000000"},"read_only":true}],
        "web_terminal":{},"metadata":{"job":"review"},
        "network":{"network":"lan","address":"10.80.0.2","mac":"02:00:00:00:00:02"}
    });
    for (mode, expect_program) in [("trusted", "/opt/firecracker"), ("jailed", "/opt/jailer")] {
        let mut spec: VmSpec = serde_json::from_value(spec.clone()).unwrap();
        spec.security.mode = serde_json::from_value(json!(mode)).unwrap();
        spec.network.as_mut().unwrap().address = Some(
            if mode == "jailed" {
                "10.80.0.3"
            } else {
                "10.80.0.2"
            }
            .parse()
            .unwrap(),
        );
        let row = firemage_queries::insert_vm(
            &db,
            &user.id,
            mode,
            serde_json::to_string(&spec).unwrap(),
            format!("{}/{mode}.sock", dir.path().display()),
        )
        .await
        .unwrap();
        let plan = runtime.launch_plan(&user.id, &row.id).await.unwrap();
        assert_eq!(plan.command[0], expect_program);
        let paths: Vec<_> = plan.calls.iter().map(|call| call.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "/machine-config",
                "/boot-source",
                "/drives/rootfs",
                "/drives/seed",
                "/drives/data",
                "/vsock",
                "/network-interfaces/eth0",
                "/mmds/config",
                "/mmds"
            ]
        );
        assert!(plan.calls.iter().all(|call| call.method == "PUT"));
        let boot = &plan.calls[1].body;
        assert_eq!(boot["boot_args"], "console=ttyS0 firemage.seed=1 init=/firemage-init ip=10.80.0.2::10.80.0.1:255.255.255.0::eth0:off".replace("10.80.0.2", &spec.network.as_ref().unwrap().address.unwrap().to_string()));
        let tap = firemage_network::identifiers(&row.id).unwrap().0;
        assert_eq!(plan.calls[6].body["host_dev_name"], tap);
        assert_eq!(plan.calls[4].body["is_read_only"], true);
        assert_eq!(
            plan.seed
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>(),
            [
                "firemage/firemage-guest",
                "firemage/terminal.json",
                "firemage/control.json",
                "firemage/mount-workload.sh",
                "firemage/mount-audit-seconds",
                "firemage/control-required",
                "firemage/workload.sh",
                "firemage/network.sh"
            ]
        );
        if mode == "jailed" {
            assert!(
                boot["kernel_image_path"]
                    .as_str()
                    .unwrap()
                    .starts_with("/resources/")
            );
            assert!(plan.command.contains(&"memory.max=805306368".to_owned()));
            assert!(
                plan.command
                    .contains(&"<reserved on first start>".to_owned())
            );
            assert!(
                plan.command
                    .ends_with(&["--log-path".to_owned(), "/firecracker.log".into()])
            );
        } else {
            assert_eq!(
                boot["kernel_image_path"],
                json!(runtime.directory(&row.id).join("kernel"))
            );
            assert!(
                plan.command.contains(&"--api-sock".to_owned())
                    && plan.command.contains(&row.socket)
            );
        }
        assert!(
            !runtime.directory(&row.id).exists(),
            "resolving must not create VM files"
        );
    }
    assert!(!dir.path().join("jailer").exists() && !dir.path().join("jailer-identities").exists());
}

#[tokio::test]
async fn external_socket_plans_have_no_command_and_prepare_applies_the_same_calls() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let runtime = runtime(dir.path(), db.clone());
    let spec = json!({"name":"attached","security":{"mode":"external"},"socket":"/tmp/external.sock","kernel":{"kind":"kernel","name":"kernel"}});
    let row = firemage_queries::insert_vm(
        &db,
        &user.id,
        "attached",
        spec.to_string(),
        "/tmp/external.sock".into(),
    )
    .await
    .unwrap();
    let plan = runtime.launch_plan(&user.id, &row.id).await.unwrap();
    assert!(plan.command.is_empty());
    assert_eq!(plan.calls.len(), 3);
    assert!(plan.seed.is_empty());
    let calls = super::firecracker_calls(
        &serde_json::from_value(spec).unwrap(),
        &super::PrepareInputs {
            kernel: "/k".into(),
            rootfs: "/r".into(),
            initrd: None,
            seed: None,
            drives: Vec::new(),
            vsock: None,
            network: None,
        },
    );
    assert_eq!(
        calls.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
        plan.calls
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn reclaim_adds_only_a_zero_inflation_reporting_device() {
    let mut spec: VmSpec = serde_json::from_value(json!({"name":"vm"})).unwrap();
    let inputs = super::PrepareInputs {
        kernel: "/kernel".into(),
        rootfs: "/rootfs".into(),
        initrd: None,
        seed: None,
        drives: Vec::new(),
        vsock: None,
        network: None,
    };
    let default_calls = super::firecracker_calls(&spec, &inputs);
    assert!(!default_calls.iter().any(|call| call.path == "/balloon"));
    spec.memory_management.reclaim = true;
    let calls = super::firecracker_calls(&spec, &inputs);
    assert_eq!(calls.len(), default_calls.len() + 1);
    assert_eq!(calls[0].body, default_calls[0].body);
    assert_eq!(calls[1].path, "/balloon");
    assert_eq!(
        calls[1].body,
        json!({"amount_mib":0,"deflate_on_oom":true,
        "stats_polling_interval_s":0,"free_page_reporting":true,"free_page_hinting":false})
    );
}

#[tokio::test]
async fn launch_plan_keeps_install_policy_per_attachment_of_the_same_asset() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let user = firemage_queries::add_user(&db, "operator".into(), None, true, None)
        .await
        .unwrap();
    let mut runtime = runtime(dir.path(), db);
    runtime.config.asset_dir = Some(dir.path().join("assets"));
    let asset = runtime
        .assets()
        .upload_file_asset(
            &user.id,
            firemage_wire::FileAssetUpload {
                alias: "shared".into(),
                filename: "config.txt".into(),
            },
            b"configuration".to_vec(),
        )
        .await
        .unwrap();
    let vm = runtime
        .define(
            &user.id,
            serde_json::from_value(json!({
                "name": "mixed-installs", "security": {"mode": "trusted"},
                "attachments": [
                    {"asset_id": asset.id, "destination": "/workspace/once", "install": "once"},
                    {"asset_id": asset.id, "destination": "/workspace/every-start"}
                ]
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let plan = runtime.launch_plan(&user.id, &vm.id).await.unwrap();
    let files = runtime.seed_files(&user.id, &vm.spec).await.unwrap();
    for (index, destination) in [None, Some("/workspace/every-start")]
        .into_iter()
        .enumerate()
    {
        let path = format!("firemage/attachments/{index}-{}", asset.id);
        let planned = plan.seed.iter().find(|entry| entry.path == path).unwrap();
        let actual = files.iter().find(|entry| entry.path == path).unwrap();
        assert_eq!(planned.destination.as_deref(), destination);
        assert_eq!(planned.destination, actual.destination);
    }
    assert!(
        plan.seed
            .iter()
            .any(|entry| entry.path == "firemage/assets.json")
    );
}

#[tokio::test]
async fn direct_boot_files_inject_only_the_copy_helper_and_match_launch_preview() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "boot-copy-owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = runtime(directory.path(), db.clone());
    runtime
        .secrets()
        .await
        .unwrap()
        .put(&owner, "config", "secret-data")
        .await
        .unwrap();
    for managed in [false, true] {
        for secret in [false, true] {
            let mut spec: VmSpec = serde_json::from_value(json!({"name":"copy-helper"})).unwrap();
            spec.name = format!("copy-helper-{managed}-{secret}");
            if secret {
                spec.secret_attachments = serde_json::from_value(
                    json!([{"secret":"config", "destination":"/workspace/config"}]),
                )
                .unwrap();
            } else {
                spec.files = serde_json::from_value(json!([{"path":"config", "content":"inline-data", "destination":"/workspace/config"}])).unwrap();
            }
            if managed {
                spec.rootfs = Some(serde_json::from_value(json!({"kind":"oci", "image":"example/app:1", "connection":{"route":{"mode":"direct"},"dns":"server"}})).unwrap());
            }
            let row = firemage_queries::insert_vm(
                &db,
                &owner,
                &spec.name,
                serde_json::to_string(&spec).unwrap(),
                directory
                    .path()
                    .join(format!("{managed}-{secret}.sock"))
                    .to_string_lossy()
                    .into(),
            )
            .await
            .unwrap();
            let files = runtime.seed_files(&owner, &spec).await.unwrap();
            let plan = runtime.launch_plan(&owner, &row.id).await.unwrap();
            for path in ["firemage/firemage-guest", "firemage/control.json"] {
                let expected = managed && path.ends_with("firemage-guest");
                assert_eq!(files.iter().any(|file| file.path == path), expected);
                assert_eq!(plan.seed.iter().any(|entry| entry.path == path), expected);
            }
            assert!(
                plan.seed
                    .iter()
                    .any(|entry| entry.path == firemage_asset_install::FILE_MANIFEST_PATH)
            );
            assert!(
                files
                    .iter()
                    .any(|file| file.destination.as_deref() == Some("/workspace/config"))
            );
            let json = serde_json::to_string(&plan).unwrap();
            assert!(!json.contains("secret-data") && !json.contains("inline-data"));
        }
    }
}
