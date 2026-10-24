use serde_json::{Value, json};

/// What the Web Shell connects to; `main` is the main process in routes and session lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Ephemeral,
    Session(String),
    Main,
}

impl Target {
    pub fn from_name(name: Option<&str>) -> Self {
        match name {
            None | Some("") => Self::Ephemeral,
            Some("main") => Self::Main,
            Some(name) => Self::Session(name.to_owned()),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Ephemeral => None,
            Self::Session(name) => Some(name),
            Self::Main => Some("main"),
        }
    }

    /// Named sessions and `main` outlive the connection and detach instead of ending.
    pub fn is_persistent(&self) -> bool {
        !matches!(self, Self::Ephemeral)
    }

    /// The ticket request; the server resolves what runs, so the browser sends no command or user.
    pub fn body(&self) -> Value {
        match self {
            Self::Ephemeral => json!({}),
            Self::Session(name) => json!({ "session": name }),
            Self::Main => json!({ "main": true }),
        }
    }

    /// Fragment of the full-screen view for this target.
    pub fn route(&self, vm: &str) -> String {
        match self.name() {
            Some(name) => format!("#vms/{vm}/shell/{name}"),
            None => format!("#vms/{vm}/shell"),
        }
    }
}

#[cfg(test)]
#[path = "tests/target_tests.rs"]
mod tests;
