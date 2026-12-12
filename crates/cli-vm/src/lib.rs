// Direct mode awaits the runtime's VM futures inline, and their layouts nest past the default 128.
#![recursion_limit = "256"]
pub mod hardware;
mod vm;
pub use vm::{
    AttachmentCommand, Command, NetworkCommand, NetworkFilter, StartFlags, read_spec, run,
};
#[cfg(test)]
mod test_args;
