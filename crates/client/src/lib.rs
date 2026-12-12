mod assets;
mod updater;
pub use updater::HostUpdateInstallError;
mod service_events;
mod service_map;
mod vm;

mod hardware;
mod managed_identities;
mod mount;
pub use mount::MountChannel;
mod shell;
pub use firemage_guest_protocol::{DetachReason, TerminalModes};
pub use shell::{InputSlot, MAX_INPUT_CHUNK, ShellChannel, ShellEvent, ShellInput};
mod shell_sessions;
mod websocket;

mod deadlines;
mod transfer;

#[cfg(test)]
mod tests;

mod client;
pub use client::*;
