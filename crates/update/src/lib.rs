//! Authenticated release metadata shared by host update consumers.
mod manifest;
mod urls;
pub use manifest::*;
pub use urls::*;

/// Release signing trust root; host configuration may explicitly replace it.
pub const DEFAULT_PUBLIC_KEY: &str = include_str!("../release-public-key.pem");

#[cfg(test)]
mod tests;
