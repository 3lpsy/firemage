pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
pub const MAX_PRIVATE_BYTES: usize = 64 * 1024;
pub const MAX_INTERNAL_MATERIAL_BYTES: usize = 1536 * 1024;
pub const MAX_CERTIFICATES: usize = 32;

pub fn ensure_identity_id(value: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        uuid::Uuid::parse_str(value).is_ok(),
        "invalid credential resource ID"
    );
    Ok(())
}
pub fn ensure_identity_alias(value: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        uuid::Uuid::parse_str(value).is_err(),
        "alias cannot look like a resource ID; choose a name such as forge-ssh"
    );
    firemage_errors::ensure_valid!(
        !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "alias must contain 1 to 64 lowercase letters, digits or hyphens"
    );
    Ok(())
}
pub fn ensure_identity_text(value: &str, maximum: usize, field: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        value.len() <= maximum && !value.chars().any(char::is_control),
        "{field} must contain at most {maximum} bytes without control characters"
    );
    Ok(())
}
pub fn ensure_identity_endpoint(host: &str, port: u16) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        port != 0 && !host.is_empty() && host.len() <= 253 && !host.contains('*'),
        "choose an exact server name and a nonzero port"
    );
    let parsed =
        url::Host::parse(host).map_err(|_| firemage_errors::invalid!("invalid server name"))?;
    firemage_errors::ensure_valid!(
        parsed.to_string().eq_ignore_ascii_case(host),
        "use the canonical server name or IP address"
    );
    Ok(())
}
