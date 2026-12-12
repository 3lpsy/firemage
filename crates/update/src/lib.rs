//! Authenticated release metadata shared by host update consumers.
mod manifest;
mod urls;
pub use manifest::*;
pub use urls::*;

#[cfg(test)]
mod tests;

mod key;
pub use key::*;
