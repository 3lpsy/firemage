use crate::{
    der::{Value, root},
    kdf::{Budget, decrypt_safe, parameters},
};
const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const ENCRYPTED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 6];
const KEY_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1, 1];
const SHROUDED_KEY_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1, 2];
const CERT_BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1, 3];

// Inspect every key bag before OpenSSL can select one. Legacy PBE providers remain disabled.
pub(crate) fn pkcs12(bytes: &[u8], password: &[u8]) -> anyhow::Result<bool> {
    let top = root(bytes)?.children()?;
    anyhow::ensure!(
        top.len() == 3 && top[0].integer()? == 3,
        "PFX requires a version 3 container with integrity protection"
    );
    let mut budget = Budget::default();
    let mac = top[2].children()?;
    anyhow::ensure!(
        (2..=3).contains(&mac.len()),
        "invalid PFX integrity parameters"
    );
    anyhow::ensure!(
        mac[1].tag == 4 && (8..=64).contains(&mac[1].bytes.len()),
        "unsupported PFX integrity salt"
    );
    let digest_info = mac[0].children()?;
    anyhow::ensure!(
        digest_info.len() == 2 && digest_info[1].tag == 4,
        "invalid PFX integrity digest"
    );
    let digest_algorithm = digest_info[0].children()?;
    anyhow::ensure!(
        !digest_algorithm.is_empty() && digest_algorithm.len() <= 2 && digest_algorithm[0].tag == 6,
        "invalid PFX integrity algorithm"
    );
    let digest_size = match digest_algorithm[0].bytes {
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1] => 32,
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 2] => 48,
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 3] => 64,
        _ => anyhow::bail!(
            "unsupported PFX integrity protection; re-export with a SHA-256, SHA-384 or SHA-512 MAC"
        ),
    };
    anyhow::ensure!(
        digest_info[1].bytes.len() == digest_size
            && digest_algorithm
                .get(1)
                .is_none_or(|value| value.tag == 5 && value.bytes.is_empty()),
        "invalid PFX integrity parameters"
    );
    budget.add(if mac.len() == 3 { mac[2].integer()? } else { 1 })?;
    let content = data_content(top[1])?;
    let authenticated = root(content)?.children()?;
    anyhow::ensure!(
        authenticated.len() <= 32,
        "PFX contains too many protected sections"
    );
    let mut keys = 0;
    let mut certs = 0;
    let mut protected = false;
    for content in authenticated {
        let fields = content.children()?;
        anyhow::ensure!(fields.len() == 2, "invalid PFX content");
        if fields[0].is_oid(DATA) {
            scan_bags(
                data_content(content)?,
                false,
                &mut keys,
                &mut certs,
                &mut protected,
                &mut budget,
            )?;
        } else if fields[0].is_oid(ENCRYPTED_DATA) {
            let wrapped = fields[1].children()?;
            anyhow::ensure!(wrapped.len() == 1, "invalid encrypted PFX content");
            let encrypted = wrapped[0].children()?;
            anyhow::ensure!(
                encrypted.len() == 2 && encrypted[0].integer()? == 0,
                "unsupported encrypted PFX content"
            );
            let info = encrypted[1].children()?;
            anyhow::ensure!(
                info.len() == 3 && info[0].is_oid(DATA) && info[2].tag == 0x80,
                "unsupported PFX encryption layout"
            );
            let plain = decrypt_safe(info[1], info[2].bytes, password, &mut budget)?;
            scan_bags(
                &plain,
                true,
                &mut keys,
                &mut certs,
                &mut protected,
                &mut budget,
            )?;
        } else {
            anyhow::bail!("unsupported PFX section; export one key and its certificate chain");
        }
    }
    anyhow::ensure!(
        keys == 1,
        "PFX must contain exactly one private key; export the intended identity separately"
    );
    anyhow::ensure!(
        certs > 0 && certs <= 32,
        "PFX must contain 1 to 32 certificates"
    );
    Ok(protected)
}
fn data_content(value: Value<'_>) -> anyhow::Result<&[u8]> {
    let fields = value.children()?;
    anyhow::ensure!(
        fields.len() == 2 && fields[0].is_oid(DATA),
        "unsupported PFX content type"
    );
    let explicit = fields[1].children()?;
    anyhow::ensure!(
        explicit.len() == 1 && explicit[0].tag == 4,
        "invalid PFX content wrapper"
    );
    Ok(explicit[0].bytes)
}
fn scan_bags(
    bytes: &[u8],
    encrypted: bool,
    keys: &mut usize,
    certs: &mut usize,
    protected: &mut bool,
    budget: &mut Budget,
) -> anyhow::Result<()> {
    for bag in root(bytes)?.children()? {
        let fields = bag.children()?;
        anyhow::ensure!((2..=3).contains(&fields.len()), "invalid PFX bag");
        if fields[0].is_oid(KEY_BAG) {
            *keys += 1;
            *protected |= encrypted;
        } else if fields[0].is_oid(SHROUDED_KEY_BAG) {
            let wrapped = fields[1].children()?;
            anyhow::ensure!(wrapped.len() == 1, "invalid protected PFX key");
            let key = wrapped[0].children()?;
            anyhow::ensure!(
                key.len() == 2 && key[1].tag == 4,
                "invalid protected PFX key"
            );
            parameters(key[0], budget)?;
            *keys += 1;
            *protected = true;
        } else if fields[0].is_oid(CERT_BAG) {
            *certs += 1;
        } else {
            anyhow::bail!("unsupported PFX bag; export one key and its certificate chain");
        }
        anyhow::ensure!(
            *keys <= 1 && *certs <= 32,
            "PFX contains multiple keys or too many certificates"
        );
    }
    Ok(())
}
