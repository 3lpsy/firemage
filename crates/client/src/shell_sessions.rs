use super::shell::too_old;
use firemage_wire::ShellSession;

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
