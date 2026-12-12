use firemage_errors::ExpectedContext;
use std::{cell::RefCell, collections::BTreeMap};

thread_local! {
    static VARIABLES: RefCell<Option<BTreeMap<String, String>>> = const { RefCell::new(None) };
}

/// Runs `render` with `${VAR}` reading only `variables`, never the process environment. A
/// server renders bundles this way, on a blocking thread, so its own environment stays private.
pub fn with_variables<T>(variables: BTreeMap<String, String>, render: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            VARIABLES.with(|cell| cell.replace(None));
        }
    }
    VARIABLES.with(|cell| cell.replace(Some(variables)));
    let _reset = Reset;
    render()
}

/// The value of `${name}`: the scoped variables when set, otherwise the environment.
fn variable(name: &str) -> Option<String> {
    VARIABLES.with(|cell| match &*cell.borrow() {
        Some(variables) => variables.get(name).cloned(),
        None => std::env::var(name).ok(),
    })
}

/// Replaces `${NAME}` with the environment variable `NAME`; `$$` is one literal dollar, so
/// `$${NAME}` stays as written. Every referenced variable must be set, so a missing value
/// fails before anything is created. Used for shell userdata, where values stay raw.
pub fn interpolate(text: &str) -> anyhow::Result<String> {
    substitute(text, |_, value| Ok(value))
}

/// The inverse for text a manifest will read back: every `$` becomes `$$`, so exported files
/// round-trip exactly, including literal `${...}` in strings and comments.
pub fn escape(text: &str) -> String {
    text.replace('$', "$$")
}

/// `interpolate` for TOML: a value is escaped inside basic strings, must hold no quote or
/// control character inside literal strings, and must be a bare token elsewhere.
pub fn interpolate_toml(text: &str) -> anyhow::Result<String> {
    substitute(text, |site, value| match site {
        Site::Basic => Ok(escape_basic(&value)),
        Site::Literal => {
            firemage_errors::ensure_valid!(
                !value.contains('\'') && !value.chars().any(is_disallowed_control),
                "value cannot appear in a TOML literal string"
            );
            Ok(value)
        }
        Site::Comment => Ok(value.replace(['\n', '\r'], " ")),
        Site::Bare => {
            firemage_errors::ensure_valid!(
                !value.is_empty()
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-+.:".contains(c)),
                "an unquoted value may hold only letters, digits and _ - + . :; quote it instead"
            );
            Ok(value)
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Site {
    Bare,
    Comment,
    Basic,
    Literal,
}

// Scans the template (never the substituted values), tracking TOML strings and comments.
fn substitute(
    text: &str,
    mut render: impl FnMut(Site, String) -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    let mut out = String::with_capacity(text.len());
    let (mut site, mut multiline) = (Site::Bare, false);
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("$$") {
            out.push('$');
            rest = after;
            continue;
        }
        if rest.starts_with("${") {
            let end = rest
                .find('}')
                .context_invalid("unterminated ${ in manifest")?;
            let name = &rest[2..end];
            crate::ensure_env_name(name)?;
            let value = variable(name)
                .context_invalid(format!("manifest references unset variable {name}"))?;
            out.push_str(&render(site, value).context_invalid(format!("variable {name}"))?);
            rest = &rest[end + 1..];
            continue;
        }
        let mut step = c.len_utf8();
        match (site, c) {
            (Site::Bare, '#') => site = Site::Comment,
            (Site::Bare, '"' | '\'') => {
                multiline = rest.starts_with("\"\"\"") || rest.starts_with("'''");
                step = if multiline { 3 } else { 1 };
                site = if c == '"' { Site::Basic } else { Site::Literal };
            }
            (Site::Comment, '\n') => site = Site::Bare,
            (Site::Basic, '\\') => step += rest[1..].chars().next().map_or(0, char::len_utf8),
            (Site::Basic, '"') | (Site::Literal, '\'') => {
                let closing = if c == '"' { "\"\"\"" } else { "'''" };
                if !multiline {
                    site = Site::Bare;
                } else if rest.starts_with(closing) {
                    step = 3;
                    site = Site::Bare;
                }
            }
            _ => {}
        }
        out.push_str(&rest[..step]);
        rest = &rest[step..];
    }
    Ok(out)
}

fn is_disallowed_control(c: char) -> bool {
    c.is_control() && c != '\t'
}

fn escape_basic(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
