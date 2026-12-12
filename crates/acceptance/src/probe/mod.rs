//! Guest-side checks, run as `fm-probe` inside the Alpine guests in place of curl, nc and ssh.

mod dispatch;
mod socks;
mod ssh_agent;
mod ssh_wire;

pub use dispatch::run;
