//! Statically linked guest executable included in host builds.

mod validate;
pub use validate::validate;

#[cfg(test)]
mod tests;

mod bundle;
pub use bundle::*;
