//! Real-server desktop browser journeys, run through `just test-e2e`.
mod api;
mod browser;
mod harness;
mod interaction;
mod profile;
mod viewport;
mod wait;
pub use harness::*;

mod oidc;
mod process;
