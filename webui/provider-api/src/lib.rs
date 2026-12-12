//! Same-origin JSON transport. Authentication stays in HttpOnly cookies.

#![allow(non_snake_case)]

mod api;
mod error;
mod host;
mod provider;
mod response;
mod session;
mod transport;
mod vm;

#[cfg(test)]
mod tests;

pub use api::*;
pub use error::ApiError;
pub use host::authority_host;
pub use provider::{ApiContext, ApiProvider, WebApiClient, use_api};
pub use session::{advance_session, generation as session_generation};
pub use transport::WebTransport;
pub use vm::{update_vm, use_vm_edit_source, use_vm_updates};
