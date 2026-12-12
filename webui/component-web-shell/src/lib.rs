//! Optional interactive guest shell and its VM configuration controls.
mod bridge;
mod connection;
mod console;
mod fullscreen;
mod header;
mod kill;
mod listing;
mod new_session;
mod session_form;
mod settings;
mod tab_bar;
mod tabs;
mod target;
mod terminal_fields;
mod terminal_form;
use bridge::ShellHandle;
use connection::{Connection, Verb};
pub use fullscreen::FullScreenShell;
pub use settings::Settings;
use tabs::{Tab, TabState};
pub use target::Target;
use terminal_fields::TerminalFields;
pub use terminal_form::{SessionRow, TerminalForm};

mod view;
pub use view::*;
