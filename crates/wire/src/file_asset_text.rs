use crate::FileAsset;
use serde::{Deserialize, Serialize};

/// Largest asset the text editor opens or saves.
pub const TEXT_ASSET_MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEndings {
    #[default]
    Lf,
    Crlf,
}

/// Why an asset cannot be edited as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotEditable {
    TooLarge,
    Binary,
    MixedLineEndings,
}
impl std::fmt::Display for NotEditable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "larger than 1 MiB",
            Self::Binary => "binary or control characters",
            Self::MixedLineEndings => "mixed line endings",
        })
    }
}

/// Asset content as the editor sees it: LF-normalized, with the original line endings.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct EditableText {
    pub content: String,
    pub line_endings: LineEndings,
}

/// Asset text is often userdata; only its size prints.
impl std::fmt::Debug for EditableText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditableText")
            .field("content", &firemage_redact::Len(self.content.len()))
            .field("line_endings", &self.line_endings)
            .finish()
    }
}

/// `GET /v1/assets/{id}/text`: `text` for editable assets, otherwise the `reason`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileAssetText {
    pub asset: FileAsset,
    #[serde(default)]
    pub text: Option<EditableText>,
    #[serde(default)]
    pub reason: Option<NotEditable>,
}

/// `PUT /v1/assets/{id}/text` body; the server restores `line_endings` before saving.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileAssetTextUpdate {
    pub content: String,
    #[serde(default)]
    pub line_endings: LineEndings,
}
impl std::fmt::Debug for FileAssetTextUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileAssetTextUpdate")
            .field("content", &firemage_redact::Len(self.content.len()))
            .field("line_endings", &self.line_endings)
            .finish()
    }
}
impl FileAssetTextUpdate {
    /// The bytes to store: CRLF input becomes LF, a lone CR is refused, then the requested
    /// endings are applied and the result must itself be editable text.
    pub fn encode(&self) -> anyhow::Result<Vec<u8>> {
        let content = self.content.replace("\r\n", "\n");
        anyhow::ensure!(
            !content.contains('\r'),
            "text must not contain carriage returns; choose line endings instead"
        );
        let content = match self.line_endings {
            LineEndings::Lf => content,
            LineEndings::Crlf => content.replace('\n', "\r\n"),
        };
        editable_text(content.as_bytes())
            .map_err(|reason| anyhow::anyhow!("asset is not editable text: {reason}"))?;
        Ok(content.into_bytes())
    }
}

/// Editable text is UTF-8 up to 1 MiB whose only C0 controls are tab, newline, form feed,
/// escape and CR inside CRLF, with CRLF used for every line ending or none.
pub fn editable_text(bytes: &[u8]) -> Result<EditableText, NotEditable> {
    if bytes.len() as u64 > TEXT_ASSET_MAX_BYTES {
        return Err(NotEditable::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| NotEditable::Binary)?;
    if text
        .bytes()
        .any(|byte| byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b))
    {
        return Err(NotEditable::Binary);
    }
    let lines = text.matches('\n').count();
    let crlf = text.matches("\r\n").count();
    if text.matches('\r').count() != crlf || (crlf != 0 && crlf != lines) {
        return Err(NotEditable::MixedLineEndings);
    }
    Ok(if crlf == 0 {
        EditableText {
            content: text.into(),
            line_endings: LineEndings::Lf,
        }
    } else {
        EditableText {
            content: text.replace("\r\n", "\n"),
            line_endings: LineEndings::Crlf,
        }
    })
}

#[cfg(test)]
#[path = "tests/file_asset_text_tests.rs"]
mod tests;
