use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_errors::ExpectedContext;
use firemage_runtime::Runtime;
use firemage_wire::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) async fn key_ids(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
) -> anyhow::Result<BTreeMap<String, String>> {
    let existing = runtime.managed_identities(owner).await?;
    let mut ids = BTreeMap::new();
    for reference in &document.identities {
        let row = existing
            .iter()
            .find(|row| row.alias == reference.alias)
            .context_invalid({
                format!(
                    "import credential {:?} separately before applying this manifest",
                    reference.alias
                )
            })?;
        firemage_errors::ensure_valid!(
            row.purpose == reference.purpose && row.active.fingerprint == reference.fingerprint,
            "credential {:?} does not match the manifest purpose and fingerprint",
            reference.alias
        );
        ids.insert(reference.alias.clone(), row.id.clone());
    }
    Ok(ids)
}

pub(super) fn trust_input(
    reference: &ManifestServerTrust,
    proxies: &BTreeMap<String, String>,
) -> anyhow::Result<TrustInput> {
    let mut input = reference.input.clone();
    if let Some(proxy) = input.configuration.proxy_id_mut() {
        *proxy = proxies
            .get(proxy)
            .context_invalid("server trust references an unknown upstream proxy")?
            .clone();
    }
    input.validate()?;
    let bytes = input
        .public_material_base64
        .as_ref()
        .map(|text| STANDARD.decode(text))
        .transpose()
        .context_invalid("invalid server trust material encoding")?
        .unwrap_or_default();
    let validated = firemage_identity_trust::validate_trust(&input.configuration, &bytes)?;
    input.public_material_base64 = if validated.canonical.is_empty() {
        None
    } else {
        Some(STANDARD.encode(&validated.canonical))
    };
    let mut actual = validated.fingerprints;
    let mut expected = reference.fingerprints.clone();
    actual.sort();
    expected.sort();
    firemage_errors::ensure_valid!(
        actual == expected,
        "server trust {:?} material does not match its fingerprints",
        input.alias
    );
    Ok(input)
}

/// Host, port and mode decide which key a trust accepts; its route and DNS do not.
fn is_same_endpoint(stored: &TrustConfiguration, input: &TrustConfiguration) -> bool {
    match (stored, input) {
        (
            TrustConfiguration::Ssh {
                host, port, mode, ..
            },
            TrustConfiguration::Ssh {
                host: next_host,
                port: next_port,
                mode: next_mode,
                ..
            },
        ) => host == next_host && port == next_port && mode == next_mode,
        _ => stored == input,
    }
}

pub(super) fn trust_differs(alias: &str) -> anyhow::Error {
    firemage_errors::conflict!(
        "server trust {alias:?} differs from this manifest; export its current pins or update trust explicitly before applying"
    )
}

/// Refuses a stored trust that would verify a different key; true when only its connection
/// differs, which an in-place update may change.
pub(super) fn ensure_existing_trust(
    reference: &ManifestServerTrust,
    input: &TrustInput,
    row: &ServerTrust,
) -> anyhow::Result<bool> {
    let mut expected = reference.fingerprints.clone();
    let mut actual = row.fingerprints.clone();
    expected.sort();
    actual.sort();
    let expected_hash = input
        .public_material_base64
        .as_ref()
        .map(|encoded| {
            STANDARD
                .decode(encoded)
                .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        })
        .transpose()?;
    let actual_hash = row
        .public_material
        .iter()
        .find(|asset| asset.role == "server-trust")
        .map(|asset| asset.sha256.as_str());
    firemage_errors::ensure_state!(
        expected_hash.as_deref() == actual_hash,
        "server trust {:?} has different public key or certificate authority material; update trust explicitly before applying",
        input.alias
    );
    if !is_same_endpoint(&row.configuration, &input.configuration) || expected != actual {
        return Err(trust_differs(&input.alias));
    }
    Ok(row.configuration != input.configuration)
}

pub(super) async fn proxy_ids(
    runtime: &Runtime,
    owner: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    Ok(runtime
        .catalog_proxies(Some(owner))
        .await?
        .into_iter()
        .map(|row| (row.input.alias, row.id))
        .collect())
}
