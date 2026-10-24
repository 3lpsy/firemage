use ssh_key::PrivateKey;

pub(crate) fn parse_private(bytes: &[u8], passphrase: &str) -> anyhow::Result<(PrivateKey, bool)> {
    // Decode armor separately: the SSH library requires 70-column PEM wrapping.
    let block = crate::pem::decode(bytes.trim_ascii())
        .map_err(|error| anyhow::anyhow!("cannot read OpenSSH private key: {error}"))?
        .ok_or_else(|| anyhow::anyhow!("OpenSSH private key is missing its BEGIN line"))?;
    anyhow::ensure!(
        block.label == "OPENSSH PRIVATE KEY" && !block.is_legacy_encrypted,
        "OpenSSH private keys must use an OPENSSH PRIVATE KEY block without legacy PEM encryption headers"
    );
    firemage_openssh_import::parse(&block.bytes, passphrase.as_bytes())
}
