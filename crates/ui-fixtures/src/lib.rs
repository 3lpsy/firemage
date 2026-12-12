//! Typed `uishot` API fixture bundles for `firemage`.

mod data;
mod routes;
mod scenarios;
mod schema;

#[cfg(test)]
mod tests;

pub use scenarios::{CLOCK_EPOCH_MS, bundle, scenario, scenario_names};
pub use schema::{
    BrowserSession, BrowserUser, FixtureBundle, Route, SCHEMA_VERSION, Scenario, SseEvent,
};
