use serde_json::{Map, Value, json};

/// One row of the Sessions table; empty command or user fields fall back to the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRow {
    pub name: String,
    /// JSON argv, like the shell command.
    pub command: String,
    pub user: String,
}

/// The default user and configured sessions as the VM form edits them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalForm {
    pub user: String,
    pub sessions: Vec<SessionRow>,
}

impl TerminalForm {
    pub fn from_spec(spec: &Value) -> Self {
        let terminal = &spec["web_terminal"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let sessions = terminal["sessions"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, session)| SessionRow {
                name: name.clone(),
                command: match &session["command"] {
                    Value::Null => String::new(),
                    command => command.to_string(),
                },
                user: text(&session["user"]),
            })
            .collect();
        Self {
            user: text(&terminal["user"]),
            sessions,
        }
    }

    /// Writes `user` and `sessions` into a `web_terminal` object. A draft keeps text that does
    /// not parse yet; a save refuses it and leaves the remaining checks to the spec validation.
    pub fn apply(&self, terminal: &mut Value, is_draft: bool) -> Result<(), String> {
        if !self.user.trim().is_empty() {
            terminal["user"] = json!(self.user.trim());
        }
        let mut sessions = Map::new();
        for row in &self.sessions {
            let name = row.name.trim();
            if name.is_empty() && is_draft {
                continue;
            }
            if name.is_empty() || sessions.contains_key(name) {
                return Err(format!(
                    "Session names must be unique and not empty: \"{name}\"."
                ));
            }
            let mut session = json!({});
            if !row.command.trim().is_empty() {
                session["command"] = match serde_json::from_str::<Vec<String>>(&row.command) {
                    Ok(command) => json!(command),
                    Err(_) if is_draft => json!(row.command),
                    Err(_) => {
                        return Err(format!(
                            "Session {name} command must be a JSON array of arguments."
                        ));
                    }
                };
            }
            if !row.user.trim().is_empty() {
                session["user"] = json!(row.user.trim());
            }
            sessions.insert(name.to_owned(), session);
        }
        if !sessions.is_empty() {
            terminal["sessions"] = Value::Object(sessions);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/terminal_form_tests.rs"]
mod tests;
