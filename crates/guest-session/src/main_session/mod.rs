mod fallback;
mod fd;
mod register;
mod run;
mod watch;

pub use register::{Registration, listen};
pub use run::main;

#[cfg(test)]
mod tests;
