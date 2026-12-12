use super::VmSpec;

/// Longest VM description in characters; inventory tables truncate long ones.
pub const MAX_DESCRIPTION_CHARS: usize = 200;

impl VmSpec {
    /// One line of plain text without control or bidirectional formatting characters, which
    /// could break table rows or reorder neighbouring text. Clients render it as text.
    pub(crate) fn ensure_description(&self) -> anyhow::Result<()> {
        let Some(description) = &self.description else {
            return Ok(());
        };
        firemage_errors::ensure_valid!(
            (1..=MAX_DESCRIPTION_CHARS).contains(&description.chars().count()),
            "description must be 1-{MAX_DESCRIPTION_CHARS} characters; omit it to clear it"
        );
        firemage_errors::ensure_valid!(
            description.trim() == description,
            "description must not start or end with whitespace"
        );
        firemage_errors::ensure_valid!(
            !description.chars().any(is_disallowed),
            "description must be one line without control or bidirectional formatting characters"
        );
        Ok(())
    }
}

fn is_disallowed(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

#[cfg(test)]
mod tests;
