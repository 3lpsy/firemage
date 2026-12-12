use crate::CredentialRuntime;
use firemage_outbound::transport::Stream;
use firemage_wire::{ServerTrust, TrustConfiguration};

impl CredentialRuntime {
    pub async fn enroll_test_ssh_trust(
        &self,
        owner: &str,
        trust: &str,
    ) -> anyhow::Result<ServerTrust> {
        self.ensure_ssh_server_trust(owner, trust).await
    }

    pub async fn connect_test_ssh_route(
        &self,
        owner: &str,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<Stream> {
        self.connect_credential_ssh(owner, configuration).await
    }
}
