//! Statically linked guest executable included in host builds.

mod validate;
pub use validate::validate;

/// The validated executable for managed guest control, network setup, mounts and terminal sessions.
pub fn bytes() -> &'static [u8] {
    include_bytes!(concat!(env!("OUT_DIR"), "/firemage-guest"))
}

#[cfg(test)]
mod tests;
