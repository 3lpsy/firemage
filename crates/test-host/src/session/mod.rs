//! One `firemage serve` over HTTPS on a private data directory, its operator login, API and CLI
//! clients, guest helpers and verified disposal.

mod api;
mod cli;
mod pty;
mod server;
mod vm;

pub use api::Api;
pub use pty::{PtyChild, answer_password_prompts};
pub use server::{OPERATOR, PASSWORD, Session};
