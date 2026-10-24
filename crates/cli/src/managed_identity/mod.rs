mod args;
mod backend;
mod backend_trust;
mod bindings;
mod command;
mod material;
mod trust;
pub use args::{Command, TrustCommand};
pub use command::run;
pub use trust::run as run_trust;

#[cfg(test)]
mod tests;
