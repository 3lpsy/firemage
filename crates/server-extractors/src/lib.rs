mod ensure;
mod identity;
mod ownership;

pub mod disposition;
pub mod error;
pub mod if_match;
pub mod upload_body;

pub use error::{Error, ErrorText, Result};
#[doc(hidden)]
pub use firemage_errors as errors;
pub use identity::{AdminIdentity, Identity};
pub use ownership::owned_vm;

mod run;
pub use run::run_param;
