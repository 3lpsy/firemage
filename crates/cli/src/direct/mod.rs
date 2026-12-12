mod apply;
mod dispatch;
mod dispose;

pub use dispatch::run;
use firemage_cli_support::direct::{check, init, open};
#[cfg(test)]
mod tests;
