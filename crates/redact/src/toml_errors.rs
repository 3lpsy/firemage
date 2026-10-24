use serde::de::DeserializeOwned;
use std::fmt;

/// Messages whose first quoted span is a field or key name, kept so the error stays useful.
const FIELD_ERRORS: [&str; 4] = [
    "unknown field",
    "missing field",
    "duplicate field",
    "duplicate key",
];

/// A TOML parse error as `line L, column C: message`, without the source excerpt the `toml`
/// Display prints and with quoted values masked. Safe to log and to return to clients.
#[derive(Debug)]
pub struct TomlError(String);

impl fmt::Display for TomlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for TomlError {}

/// `error` without its source excerpt; `text` is the parsed document, used for the position.
pub fn toml_error(error: &toml::de::Error, text: &str) -> TomlError {
    let position = error
        .span()
        .map(|span| {
            let before = text.get(..span.start).unwrap_or(text);
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            format!("line {line}, column {column}: ")
        })
        .unwrap_or_default();
    TomlError(format!("{position}{}", mask_values(error.message())))
}

/// `toml::from_str` whose error never echoes the document.
pub fn from_toml<T: DeserializeOwned>(text: &str) -> Result<T, TomlError> {
    toml::from_str(text).map_err(|error| toml_error(&error, text))
}

/// The first line of a serde or TOML message with every quoted span but a field name
/// replaced by `…`, because serde echoes values (`invalid type: string "..."`).
pub fn mask_values(message: &str) -> String {
    let line = message.lines().next().unwrap_or("").trim();
    if FIELD_ERRORS.iter().any(|prefix| line.starts_with(prefix)) {
        // Keep `unknown field `name`` and drop the list of expected names after it.
        if let Some(end) = line
            .find('`')
            .and_then(|start| line[start + 1..].find('`').map(|end| start + end + 2))
        {
            return line[..end].to_owned();
        }
    }
    let mut output = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        output.push(c);
        if c != '`' && c != '"' {
            continue;
        }
        output.push('…');
        let mut is_escaped = false;
        for inner in chars.by_ref() {
            if inner == c && !is_escaped {
                output.push(c);
                break;
            }
            is_escaped = c == '"' && inner == '\\' && !is_escaped;
        }
    }
    output
}
