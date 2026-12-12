//! Dual-target HTTP API client for the Firemage web UI and native tests.

mod client;
mod error;
mod failure;
mod http;
mod request;
mod transport;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

pub use client::ApiClient;
pub use error::ApiClientError;
pub use failure::ApiFailure;
pub use http::HttpTransport;
pub use request::{ApiRequest, ApiResponse, Method};
pub use transport::Transport;
