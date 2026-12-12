use anyhow::Context;
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_manifest::Manifest;
use firemage_runtime::Runtime;
use firemage_wire::*;

pub(super) async fn catalog(
    runtime: &Runtime,
    owner: &str,
    manifest: &mut Manifest,
) -> anyhow::Result<()> {
    for row in runtime.managed_identities(owner).await? {
        manifest.identities.push(ManifestIdentity {
            alias: row.alias,
            purpose: row.purpose,
            fingerprint: row.active.fingerprint,
        });
    }
    let proxies = runtime.catalog_proxies(Some(owner)).await?;
    for row in runtime.server_trusts(owner).await? {
        let mut configuration = row.configuration;
        if let Some(reference) = configuration.proxy_id_mut() {
            *reference = proxies
                .iter()
                .find(|proxy| proxy.id == *reference)
                .context("server trust proxy is missing")?
                .input
                .alias
                .clone();
        }
        let public_material_base64 = if let Some(asset) = row
            .public_material
            .iter()
            .find(|asset| asset.role == "server-trust")
        {
            let current = firemage_queries::file_asset(&runtime.db, owner, &asset.asset_id).await?;
            anyhow::ensure!(
                current.sha256 == asset.sha256,
                "server trust asset no longer matches its pinned hash"
            );
            Some(
                STANDARD.encode(
                    runtime
                        .assets()
                        .file_asset_content(owner, &asset.asset_id)
                        .await?,
                ),
            )
        } else {
            None
        };
        manifest.server_trust.push(ManifestServerTrust {
            input: TrustInput {
                alias: row.alias,
                description: row.description,
                configuration,
                public_material_base64,
            },
            fingerprints: row.fingerprints,
        });
    }
    Ok(())
}

pub(super) async fn policy(
    runtime: &Runtime,
    owner: &str,
    policy: &mut EgressPolicy,
) -> anyhow::Result<()> {
    let providers = runtime.catalog_credential_providers(owner).await?;
    for reference in policy
        .http
        .iter_mut()
        .flat_map(|http| &mut http.rules)
        .filter_map(|rule| rule.signing.as_mut())
        .filter_map(|signing| signing.provider_reference_mut())
    {
        *reference = providers
            .iter()
            .find(|row| row.id == *reference)
            .context("signing credential provider is missing")?
            .input
            .name
            .clone();
    }
    let identities = runtime.managed_identities(owner).await?;
    let trusts = runtime.server_trusts(owner).await?;
    for selection in policy
        .http
        .iter_mut()
        .flat_map(|http| &mut http.rules)
        .filter_map(|rule| rule.client_identity.as_mut())
    {
        selection.identity_id = identities
            .iter()
            .find(|row| row.id == selection.identity_id)
            .context("client credential is missing")?
            .alias
            .clone();
        if let Some(reference) = &mut selection.server_trust_id {
            *reference = trusts
                .iter()
                .find(|row| row.id == *reference)
                .context("TLS server trust is missing")?
                .alias
                .clone();
        }
    }
    Ok(())
}

pub(super) async fn bindings(
    runtime: &Runtime,
    owner: &str,
    vm: &str,
    name: &str,
    manifest: &mut Manifest,
) -> anyhow::Result<()> {
    let current = runtime.vm_identity_bindings(owner, vm).await?;
    let trusts = runtime.server_trusts(owner).await?;
    let mut bindings = Vec::new();
    for binding in current.bindings {
        let mut input = binding.input;
        input.identity_id = binding.identity_alias;
        if let Some(ssh) = &mut input.ssh {
            ssh.trust_id = trusts
                .iter()
                .find(|row| row.id == ssh.trust_id)
                .context("SSH server trust is missing")?
                .alias
                .clone();
        }
        bindings.push(input);
    }
    manifest.identity_bindings.push(ManifestIdentityBindings {
        vm: name.into(),
        bindings,
    });
    Ok(())
}

// Keep managed credential policies on the manifest path that checks public pins at publication.
pub(super) async fn vm_config(
    runtime: &Runtime,
    owner: &str,
    vm: &str,
    text: &str,
    manifest: &mut Manifest,
) -> anyhow::Result<String> {
    let mut document: VmConfigDocument = toml::from_str(text)?;
    if let Some(mut definition) = document.vm.egress.take_if(|policy| {
        policy.http.iter().flat_map(|http| &http.rules).any(|rule| {
            rule.client_identity.is_some()
                || rule
                    .signing
                    .as_ref()
                    .is_some_and(|signing| signing.provider_reference().is_some())
        })
    }) {
        policy(runtime, owner, &mut definition).await?;
        let alias = format!("vm-{}-credentials", &vm[..16]);
        anyhow::ensure!(!manifest.egress.iter().any(|entry| matches!(entry, firemage_manifest::Entry::Inline(entry) if entry.alias == alias)), "generated VM policy alias is already in use");
        manifest.add_egress(firemage_manifest::Entry::Inline(
            firemage_manifest::PolicySource::try_from(firemage_manifest::PolicyEntry {
                alias: alias.clone(),
                policy: definition,
            })?,
        ))?;
        document.egress_policy_aliases = vec![alias].into();
    }
    Ok(toml::to_string_pretty(&document)?)
}
