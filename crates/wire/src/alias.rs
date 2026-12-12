//! The 0.23 rule for new and renamed names and aliases. Stored names keep their older,
//! lenient validators for loading, lookups and references; only creates and renames add this.

/// Longest alias: one DNS label.
pub const ALIAS_MAX_LEN: usize = 63;

/// The rule as shown to people, after the object kind.
pub const ALIAS_RULE: &str =
    "must be 1-63 letters, digits or dashes, starting and ending with a letter or digit";

/// Whether `value` is 1-63 ASCII letters, digits or dashes with a letter or digit at both
/// ends, and not shaped like an ID (the CLI resolves those as IDs).
pub fn is_alias(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=ALIAS_MAX_LEN).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
        && !crate::is_asset_id(value)
}

/// Refuses a new or renamed `kind` (such as "VM name") that breaks the rule.
pub fn ensure_alias(kind: &str, value: &str) -> anyhow::Result<()> {
    firemage_errors::ensure_valid!(!crate::is_asset_id(value), "{kind} cannot look like an ID");
    firemage_errors::ensure_valid!(is_alias(value), "{kind} {ALIAS_RULE}");
    Ok(())
}

/// `ensure_alias`, except a value equal to the stored `previous` passes, so objects named
/// before 0.23 stay editable under their current name.
pub fn ensure_alias_change(kind: &str, value: &str, previous: Option<&str>) -> anyhow::Result<()> {
    if previous == Some(value) {
        return Ok(());
    }
    ensure_alias(kind, value)
}

/// A rule-abiding alias from free text plus `suffix` (such as `-copy` or `-2`): each run of
/// other characters becomes one dash and the text is cut so the suffix fits. `None` when no
/// letter or digit remains or the result would look like an ID.
pub fn alias_from(text: &str, suffix: &str) -> Option<String> {
    let mut stem = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            stem.push(c);
        } else if !stem.is_empty() && !stem.ends_with('-') {
            stem.push('-');
        }
    }
    stem.truncate(ALIAS_MAX_LEN.checked_sub(suffix.len())?);
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        return None;
    }
    let alias = format!("{stem}{suffix}");
    is_alias(&alias).then_some(alias)
}
