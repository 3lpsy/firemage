pub fn ensure_name(value: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(
        !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "name must contain 1-64 letters, digits, underscores or hyphens"
    );
    Ok(())
}
