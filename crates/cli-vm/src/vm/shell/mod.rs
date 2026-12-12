mod args;
mod detach;
mod outcome;
mod pump;
mod run;
mod terminal;

pub use args::ShellArgs;
pub use detach::{DEFAULT_KEYS, DetachKeys, InterruptMode};
pub use run::{Plan, run, run_plan};

#[cfg(test)]
mod tests;
