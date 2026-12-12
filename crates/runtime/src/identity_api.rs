use crate::Runtime;
use firemage_wire::*;

impl Runtime {
    pub async fn fence_owner_credentials(&self, owner: &str) -> anyhow::Result<()> {
        self.credentials().fence_owner_credentials(owner).await
    }
    pub async fn shutdown_credentials(&self) {
        self.credentials().shutdown_credentials().await
    }
    pub async fn vm_identity_bindings(
        &self,
        owner: &str,
        vm: &str,
    ) -> anyhow::Result<VmIdentityBindings> {
        self.credentials().vm_identity_bindings(owner, vm).await
    }
    pub async fn set_vm_identity_bindings(
        &self,
        owner: &str,
        vm: &str,
        input: IdentityBindingsUpdate,
    ) -> anyhow::Result<VmIdentityBindings> {
        let updated = self
            .credentials()
            .set_vm_identity_bindings(owner, vm, input)
            .await?;
        log_bindings_updated(vm, &updated);
        Ok(updated)
    }
    pub async fn set_vm_identity_bindings_pinned(
        &self,
        owner: &str,
        vm: &str,
        input: IdentityBindingsUpdate,
        pins: &CredentialPins,
    ) -> anyhow::Result<VmIdentityBindings> {
        let updated = self
            .credentials()
            .set_vm_identity_bindings_pinned(owner, vm, input, pins)
            .await?;
        log_bindings_updated(vm, &updated);
        Ok(updated)
    }
    pub async fn drain_credential_observations(&self) -> anyhow::Result<()> {
        self.credentials().drain_credential_observations().await
    }
    pub async fn lock_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityLock,
    ) -> anyhow::Result<()> {
        self.credentials()
            .lock_managed_identity(owner, id, input)
            .await
    }
    pub async fn unlock_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityUnlock,
    ) -> anyhow::Result<()> {
        self.credentials()
            .unlock_managed_identity(owner, id, input)
            .await
    }
    pub async fn managed_identity_page(
        &self,
        owner: &str,
        query: &PageQuery,
        purpose: Option<IdentityPurpose>,
    ) -> anyhow::Result<Page<ManagedIdentity>> {
        self.credentials()
            .managed_identity_page(owner, query, purpose)
            .await
    }
    pub async fn server_trust_page(
        &self,
        owner: &str,
        query: &PageQuery,
        kind: Option<&str>,
    ) -> anyhow::Result<Page<ServerTrust>> {
        self.credentials()
            .server_trust_page(owner, query, kind)
            .await
    }
    pub async fn managed_identity_events(
        &self,
        owner: &str,
        query: &PageQuery,
        identity: Option<&str>,
        vm: Option<&str>,
        outcome: Option<&str>,
    ) -> anyhow::Result<Page<IdentityEvent>> {
        self.credentials()
            .managed_identity_events(owner, query, identity, vm, outcome)
            .await
    }
    pub async fn certify_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityCertificateUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        self.credentials()
            .certify_managed_identity(owner, id, input)
            .await
    }
    pub async fn managed_identities(&self, owner: &str) -> anyhow::Result<Vec<ManagedIdentity>> {
        self.credentials().managed_identities(owner).await
    }
    pub async fn managed_identity(&self, owner: &str, id: &str) -> anyhow::Result<ManagedIdentity> {
        self.credentials().managed_identity(owner, id).await
    }
    pub async fn managed_identity_usage(
        &self,
        owner: &str,
        id: &str,
    ) -> anyhow::Result<Vec<IdentityUsage>> {
        self.credentials().managed_identity_usage(owner, id).await
    }
    pub async fn server_trusts(&self, owner: &str) -> anyhow::Result<Vec<ServerTrust>> {
        self.credentials().server_trusts(owner).await
    }
    pub async fn server_trust(&self, owner: &str, id: &str) -> anyhow::Result<ServerTrust> {
        self.credentials().server_trust(owner, id).await
    }
    pub async fn create_server_trust(
        &self,
        owner: &str,
        input: TrustInput,
    ) -> anyhow::Result<ServerTrust> {
        self.credentials().create_server_trust(owner, input).await
    }
    pub async fn update_server_trust(
        &self,
        owner: &str,
        id: &str,
        input: TrustUpdate,
    ) -> anyhow::Result<ServerTrust> {
        self.credentials()
            .update_server_trust(owner, id, input)
            .await
    }
    pub async fn delete_server_trust(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        self.credentials().delete_server_trust(owner, id).await
    }
    pub async fn validate_managed_identity(
        &self,
        owner: &str,
        input: IdentityImport,
    ) -> anyhow::Result<IdentityImportPreview> {
        self.credentials()
            .validate_managed_identity(owner, input)
            .await
    }
    pub async fn check_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        self.credentials()
            .check_managed_identity(owner, id, input)
            .await
    }
    pub async fn import_managed_identity(
        &self,
        owner: &str,
        input: IdentityImport,
    ) -> anyhow::Result<ManagedIdentity> {
        self.credentials()
            .import_managed_identity(owner, input)
            .await
    }
    pub async fn rotate_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityRotate,
    ) -> anyhow::Result<ManagedIdentity> {
        self.credentials()
            .rotate_managed_identity(owner, id, input)
            .await
    }
    pub async fn update_managed_identity(
        &self,
        owner: &str,
        id: &str,
        input: IdentityUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        self.credentials()
            .update_managed_identity(owner, id, input)
            .await
    }
    pub async fn delete_managed_identity(&self, owner: &str, id: &str) -> anyhow::Result<()> {
        self.credentials().delete_managed_identity(owner, id).await
    }
}

fn log_bindings_updated(vm: &str, updated: &VmIdentityBindings) {
    tracing::info!(
        vm,
        log_source = "credentials",
        revision = updated.revision,
        bindings = updated.bindings.len(),
        "credential bindings updated"
    );
}

#[cfg(test)]
mod tests;
