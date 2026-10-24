use tracing_subscriber::filter::LevelFilter;

/// The default level a process logs at; `RUST_LOG` layers on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// `serve`: lifecycle at info.
    Server,
    /// Every other verb: warnings and errors.
    Command,
}

impl Profile {
    pub(crate) fn level(self) -> LevelFilter {
        match self {
            Self::Server => LevelFilter::INFO,
            Self::Command => LevelFilter::WARN,
        }
    }
}

/// Log file encoding; stderr is always text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Text,
    /// One flattened JSON object per line, with the current span's fields.
    Json,
}
