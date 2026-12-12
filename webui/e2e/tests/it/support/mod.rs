//! Real-server desktop browser journeys, run through `just cargo-e2e`.
mod api;
mod browser;
mod database;
mod harness;
mod inputs;
mod interaction;
mod profile;
mod viewport;
mod wait;
pub use harness::*;

mod oidc;
mod process;
