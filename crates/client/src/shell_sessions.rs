use super::shell::too_old;
use firemage_wire::{ShellSession, ShellSessionDefinition};

impl super::Client {
    /// Named sessions of a running VM. `vm` must be a UUID; entries are guest text, so callers
    /// strip controls before printing them.
    pub async fn shell_sessions(&self, vm: &str) -> anyhow::Result<Vec<ShellSession>> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        let path = format!("/v1/vms/{vm}/shell/sessions");
        self.get(&path)
            .await
            .map_err(|error| too_old(error, Some("session")))
    }

    /// Hangs up a named session; its processes get SIGKILL after a grace period.
    pub async fn kill_shell_session(&self, vm: &str, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        firemage_guest_protocol::validate_session_name(name)?;
        let path = format!("/v1/vms/{vm}/shell/sessions/{name}");
        match self.delete(&path).await {
            Ok(_) => Ok(()),
            // An older server has no such route; the VM itself was resolved before this call.
            Err(error)
                if error.to_string().starts_with("Firemage HTTP 404")
                    && !error.to_string().contains("no such shell session") =>
            {
                Err(too_old(
                    anyhow::anyhow!("Firemage HTTP 405"),
                    Some("session"),
                ))
            }
            Err(error) => Err(too_old(error, Some("session"))),
        }
    }
}

impl super::Client {
    /// Sessions added to a VM outside its definition; listed while it is stopped too.
    pub async fn added_shell_sessions(
        &self,
        vm: &str,
    ) -> anyhow::Result<Vec<ShellSessionDefinition>> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        self.get(&format!("/v1/vms/{vm}/shell/added-sessions"))
            .await
    }

    /// Stores a named session that starts on its first attach; names are unique per VM.
    pub async fn add_shell_session(
        &self,
        vm: &str,
        session: &ShellSessionDefinition,
    ) -> anyhow::Result<ShellSessionDefinition> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        session.validate()?;
        self.post(&format!("/v1/vms/{vm}/shell/added-sessions"), session)
            .await
    }

    /// Kills an added session if it runs, then removes it; configured sessions are refused.
    pub async fn delete_shell_session(&self, vm: &str, name: &str) -> anyhow::Result<()> {
        anyhow::ensure!(uuid::Uuid::parse_str(vm).is_ok(), "invalid VM ID");
        firemage_guest_protocol::validate_session_name(name)?;
        self.delete(&format!("/v1/vms/{vm}/shell/added-sessions/{name}"))
            .await?;
        Ok(())
    }
}
