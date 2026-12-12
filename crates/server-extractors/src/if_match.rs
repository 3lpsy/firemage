use axum::http::{HeaderMap, header::IF_MATCH};
use firemage_errors::ExpectedContext;

/// The optional 64-hex revision in one `If-Match` header, quoted or bare; `label` names
/// the expected value in errors.
pub fn expected_revision(headers: &HeaderMap, label: &str) -> anyhow::Result<Option<String>> {
    let mut values = headers.get_all(IF_MATCH).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    firemage_errors::ensure_valid!(values.next().is_none(), "send one {label} in If-Match");
    let value = value
        .to_str()
        .context_invalid(format!("If-Match must contain the {label}"))?;
    let revision = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value);
    firemage_errors::ensure_valid!(
        revision.len() == 64
            && revision
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "If-Match must contain the {label}"
    );
    Ok(Some(revision.to_owned()))
}
