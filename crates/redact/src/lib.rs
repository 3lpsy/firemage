//! Secret-safe formatting shared by native crates and WebAssembly: a `Secret<T>` wrapper,
//! URL and TOML error redaction, and the textual scrubber the log writers apply.
mod scrub;
mod secret;
mod toml_errors;
mod urls;

pub use scrub::scrub;
pub use secret::{Items, Len, Redacted, Secret};
pub use toml_errors::{TomlError, from_toml, mask_values, toml_error};
pub use urls::{redact_url, redact_url_str};

/// The marker every redaction prints in place of a value.
pub const MASK: &str = "<redacted>";

#[cfg(test)]
mod tests;
