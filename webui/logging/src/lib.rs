//! Browser logging owns console output, the existing tracing error channel and the application panic hook.
#[cfg(any(target_arch = "wasm32", test))]
mod errors;
pub use tracing::{debug, error, info, trace, warn};

mod init;
pub use init::*;
