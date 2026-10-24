mod fallback;
mod fd;
mod register;
mod run;
mod watch;

pub use register::{Registration, listen};
pub use run::main;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "tests/shutdown_tests.rs"]
mod shutdown_tests;
