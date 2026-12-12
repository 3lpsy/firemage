use crate::{Runtime, ShellSessionError};
use firemage_wire::{ShellSessionDefinition, VmSpec};

/// A session name or count clash, or a VM without shell access; the server answers 409.
#[derive(Debug)]
pub struct ShellSessionConflict(pub String);

impl std::fmt::Display for ShellSessionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShellSessionConflict {}

impl Runtime {
    /// The sessions added to an owned VM; these work while it is stopped too.
    pub async fn added_shell_sessions(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Vec<ShellSessionDefinition>> {
        firemage_queries::vm(&self.db, owner, id).await?;
        firemage_queries::added_shell_sessions(&self.db, owner, id).await
    }

    /// Stores a session under the VM lock, so its name cannot race a configuration edit that
    /// adds the same configured name. It starts on its first attach, like a configured one.
    pub async fn add_shell_session(
        &self,
        owner: &str,
        id: &str,
        session: &ShellSessionDefinition,
    ) -> anyhow::Result<()> {
        session.validate()?;
        let _vm = self.lock(id).await;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let terminal = spec
            .web_terminal
            .filter(|_| spec.socket.is_none())
            .ok_or_else(|| ShellSessionConflict("Web Terminal is disabled".into()))?;
        let added = firemage_queries::added_shell_sessions(&self.db, owner, id).await?;
        terminal
            .ensure_can_add(session, &added)
            .map_err(|error| ShellSessionConflict(error.to_string()))?;
        firemage_queries::insert_shell_session(&self.db, owner, id, session, now_ms()).await?;
        tracing::info!(vm = id, session = %session.name, "shell session added");
        Ok(())
    }

    /// Kills the guest session of a running VM first, so a failure changes nothing and a
    /// deleted session leaves no process behind. Configured sessions belong to the VM config.
    pub async fn delete_shell_session(
        &self,
        owner: &str,
        id: &str,
        name: &str,
    ) -> anyhow::Result<()> {
        firemage_guest_protocol::validate_session_name(name)?;
        let row = firemage_queries::vm(&self.db, owner, id).await?;
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        let added = firemage_queries::added_shell_sessions(&self.db, owner, id).await?;
        if !added.iter().any(|session| session.name == name) {
            if spec
                .web_terminal
                .as_ref()
                .is_some_and(|terminal| terminal.sessions.contains_key(name))
            {
                return Err(ShellSessionConflict(format!(
                    "session {name} is configured by the VM; remove it in the VM configuration"
                ))
                .into());
            }
            return Err(firemage_queries::NotFound("added session").into());
        }
        if row.state == "running" && spec.web_terminal.is_some() {
            match self.kill_shell_session(owner, id, name).await {
                Err(error)
                    if !matches!(
                        error.downcast_ref::<ShellSessionError>(),
                        Some(ShellSessionError::NotFound | ShellSessionError::OldGuest)
                    ) =>
                {
                    return Err(error);
                }
                _ => {}
            }
        }
        firemage_queries::delete_shell_session(&self.db, owner, id, name).await?;
        tracing::info!(vm = id, session = name, "shell session deleted");
        Ok(())
    }

    /// Configured names may not shadow added ones; the edit fails until the added one is gone.
    pub(crate) async fn ensure_added_names_free(
        &self,
        owner: &str,
        id: &str,
        spec: &VmSpec,
    ) -> anyhow::Result<()> {
        let Some(terminal) = &spec.web_terminal else {
            return Ok(());
        };
        let added = firemage_queries::added_shell_sessions(&self.db, owner, id).await?;
        if let Some(session) = added
            .iter()
            .find(|session| terminal.sessions.contains_key(&session.name))
        {
            return Err(firemage_errors::conflict!(
                "web_terminal.sessions.{0}: a session of this name was added to the VM; delete it first with `firemage vm session delete VM {0}`",
                session.name
            ));
        }
        Ok(())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

#[cfg(test)]
mod tests;
