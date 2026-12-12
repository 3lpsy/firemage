//! Browser session state. No bearer credentials are persisted by the UI.
mod provider;
mod state;
pub use firemage_webui_provider_api::is_oidc_failure;
pub use provider::{use_auth, use_auth_provider};
pub use state::Auth;

#[cfg(test)]
mod tests;
