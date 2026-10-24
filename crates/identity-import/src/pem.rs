use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

pub(crate) struct PemBlock {
    pub label: String,
    pub bytes: Zeroizing<Vec<u8>>,
    pub is_legacy_encrypted: bool,
}

pub(crate) fn decode(bytes: &[u8]) -> anyhow::Result<Option<PemBlock>> {
    if !bytes.starts_with(b"-----BEGIN ") {
        return Ok(None);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| anyhow::anyhow!("invalid PEM text"))?;
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let label = first
        .strip_prefix("-----BEGIN ")
        .and_then(|v| v.strip_suffix("-----"))
        .ok_or_else(|| anyhow::anyhow!("invalid PEM header"))?;
    let end = format!("-----END {label}-----");
    let mut encoded = Zeroizing::new(String::new());
    let mut ended = false;
    let mut proc_type = false;
    let mut dek_info = false;
    let mut data_started = false;
    for line in lines {
        if ended {
            anyhow::ensure!(line.trim().is_empty(), "provide exactly one private key");
            continue;
        }
        if line == end {
            ended = true;
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            anyhow::ensure!(!data_started, "PEM header appears inside key data");
            match name {
                "Proc-Type" => {
                    anyhow::ensure!(
                        !proc_type && value.trim() == "4,ENCRYPTED",
                        "invalid PEM protection header"
                    );
                    proc_type = true;
                }
                "DEK-Info" => {
                    anyhow::ensure!(
                        !dek_info && value.trim().split_once(',').is_some(),
                        "invalid PEM encryption header"
                    );
                    dek_info = true;
                }
                _ => anyhow::bail!("unsupported PEM private key header"),
            }
            continue;
        }
        if line.is_empty() {
            continue;
        }
        data_started = true;
        encoded.push_str(line.trim());
    }
    anyhow::ensure!(ended, "missing PEM footer");
    let bytes = STANDARD
        .decode(encoded.as_bytes())
        .map_err(|_| anyhow::anyhow!("invalid PEM encoding"))?;
    anyhow::ensure!(proc_type == dek_info, "incomplete PEM encryption headers");
    Ok(Some(PemBlock {
        label: label.into(),
        bytes: Zeroizing::new(bytes),
        is_legacy_encrypted: proc_type,
    }))
}
pub(crate) fn upload(value: &str) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    anyhow::ensure!(
        value.len() <= firemage_managed_identity_types::MAX_INTERNAL_MATERIAL_BYTES,
        "key upload exceeds 1 MiB"
    );
    let bytes = Zeroizing::new(
        STANDARD
            .decode(value)
            .map_err(|_| anyhow::anyhow!("upload is not valid base64"))?,
    );
    anyhow::ensure!(
        !bytes.is_empty() && bytes.len() <= firemage_managed_identity_types::MAX_IMPORT_BYTES,
        "key upload must contain 1 byte to 1 MiB"
    );
    Ok(bytes)
}
