use crate::sessions::{DetachReason, SessionInfo};
use serde::{Deserialize, Serialize};

pub const PORT: u32 = 1024;
/// `Open` sessions; every helper understands them.
pub const VERSION: u32 = 1;
/// `Attach` and later session frames; older helpers reject them as unknown variants.
pub const SESSION_VERSION: u32 = 2;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ClientMessage {
    Open {
        version: u32,
        command: Vec<String>,
        rows: u16,
        cols: u16,
    },
    /// `session: None` is an ephemeral PTY; `command` is resolved by the server and never empty.
    /// A named session is created when absent; otherwise `command`, `user` and `cwd` are ignored.
    Attach {
        version: u32,
        session: Option<String>,
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        /// Absolute working directory, entered after the privilege drop; older helpers refuse it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        rows: u16,
        cols: u16,
    },
    Input {
        data: String,
    },
    Resize {
        rows: u16,
        cols: u16,
    },
    /// Ends an ephemeral session; a named one is only detached.
    Close,
    /// Unplugs a named session's attachment; the guest answers `Detached { Requested }`.
    Detach,
    /// The only frame on its connection; answered once with `Sessions`.
    List {
        version: u32,
    },
    /// The only frame on its connection; answered once with `Killed` or `Error`.
    Kill {
        version: u32,
        session: String,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ServerMessage {
    Ready,
    Attached {
        session: Option<String>,
        created: bool,
    },
    Output {
        data: String,
    },
    /// `signal` is set when the process was killed; older helpers omit it.
    Exit {
        code: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<i32>,
    },
    Error {
        message: String,
    },
    /// The attachment ended while the named session keeps running.
    Detached {
        reason: DetachReason,
    },
    Sessions {
        sessions: Vec<SessionInfo>,
    },
    Killed,
}

/// Size marker for terminal payloads; this crate stays free of host dependencies.
struct Bytes(usize);

impl std::fmt::Debug for Bytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<{} bytes>", self.0)
    }
}

/// argv and keystrokes can hold credentials; only their sizes print.
impl std::fmt::Debug for ClientMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open {
                version,
                command,
                rows,
                cols,
            } => f
                .debug_struct("Open")
                .field("version", version)
                .field("command", &Bytes(command.iter().map(String::len).sum()))
                .field("rows", rows)
                .field("cols", cols)
                .finish(),
            Self::Attach {
                version,
                session,
                command,
                user,
                cwd,
                rows,
                cols,
            } => f
                .debug_struct("Attach")
                .field("version", version)
                .field("session", session)
                .field("command", &Bytes(command.iter().map(String::len).sum()))
                .field("user", user)
                .field("cwd", cwd)
                .field("rows", rows)
                .field("cols", cols)
                .finish(),
            Self::Input { data } => f
                .debug_struct("Input")
                .field("data", &Bytes(data.len()))
                .finish(),
            Self::Resize { rows, cols } => f
                .debug_struct("Resize")
                .field("rows", rows)
                .field("cols", cols)
                .finish(),
            Self::Close => f.write_str("Close"),
            Self::Detach => f.write_str("Detach"),
            Self::List { version } => f.debug_struct("List").field("version", version).finish(),
            Self::Kill { version, session } => f
                .debug_struct("Kill")
                .field("version", version)
                .field("session", session)
                .finish(),
        }
    }
}

/// Terminal output can echo credentials; only its size prints.
impl std::fmt::Debug for ServerMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready => f.write_str("Ready"),
            Self::Attached { session, created } => f
                .debug_struct("Attached")
                .field("session", session)
                .field("created", created)
                .finish(),
            Self::Output { data } => f
                .debug_struct("Output")
                .field("data", &Bytes(data.len()))
                .finish(),
            Self::Exit { code, signal } => f
                .debug_struct("Exit")
                .field("code", code)
                .field("signal", signal)
                .finish(),
            Self::Error { message } => f.debug_struct("Error").field("message", message).finish(),
            Self::Detached { reason } => {
                f.debug_struct("Detached").field("reason", reason).finish()
            }
            Self::Sessions { sessions } => f
                .debug_struct("Sessions")
                .field("sessions", sessions)
                .finish(),
            Self::Killed => f.write_str("Killed"),
        }
    }
}
