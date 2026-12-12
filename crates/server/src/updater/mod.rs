mod handlers;
mod transfer;
pub(crate) use handlers::{UpdateChecks, check, install, status};

#[cfg(test)]
mod tests;
