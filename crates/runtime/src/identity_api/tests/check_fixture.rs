use firemage_wire::*;

pub async fn capability_binding(
    runtime: &crate::Runtime,
    owner: &str,
    trust: &str,
) -> (String, IdentityCheck) {
    let key =
        ssh_key::PrivateKey::random(&mut ssh_key::rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
    let public = key.public_key();
    let asset = runtime
        .assets()
        .upload_file_asset(
            owner,
            FileAssetUpload {
                alias: "probe-public-key".into(),
                filename: "probe.pub".into(),
            },
            public.to_openssh().unwrap(),
        )
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let metadata = IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: public.fingerprint(Default::default()).to_string(),
        public_key_digest: public.fingerprint(Default::default()).to_string(),
        unlock_mode: UnlockMode::Manual,
        created_at: firemage_queries::now(),
        certificate: None,
        public_material: vec![PublicMaterial {
            asset_id: asset.id,
            sha256: asset.sha256,
            role: "public-key".into(),
        }],
    };
    // Capability checks need public material only; no signing worker or private key is installed.
    firemage_queries::insert_managed_identity(
        &runtime.db,
        owner,
        firemage_queries::NewManagedIdentity {
            id: &id,
            alias: "capability-probe",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &metadata,
            ciphertext: "unused-for-capability-check".into(),
        },
    )
    .await
    .unwrap();
    let vm = firemage_queries::insert_vm(
        &runtime.db,
        owner,
        "probe-vm",
        serde_json::json!({"name":"probe-vm"}).to_string(),
        runtime
            .config
            .data_dir()
            .join("probe.sock")
            .to_string_lossy()
            .into_owned(),
    )
    .await
    .unwrap();
    firemage_queries::replace_identity_bindings(
        &runtime.db,
        owner,
        &vm.id,
        &IdentityBindingsUpdate {
            revision: 0,
            bindings: vec![IdentityBindingInput {
                identity_id: id.clone(),
                alias: "probe".into(),
                purpose: IdentityPurpose::SshAuth,
                enabled: true,
                configure_git: false,
                ssh: Some(SshBindingPolicy {
                    remote_users: vec!["probe".into()],
                    trust_id: trust.into(),
                    require_host_bound: false,
                }),
            }],
        },
    )
    .await
    .unwrap();
    (
        id,
        IdentityCheck {
            vm_id: vm.id,
            binding_alias: "probe".into(),
            authenticate: false,
        },
    )
}
