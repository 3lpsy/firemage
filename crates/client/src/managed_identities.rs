use crate::Client;
use firemage_wire::*;

impl Client {
    pub async fn managed_identities(&self) -> anyhow::Result<Vec<ManagedIdentity>> {
        self.get("/v1/identities").await
    }
    pub async fn managed_identity(&self, id: &str) -> anyhow::Result<ManagedIdentity> {
        ensure_identity_id(id)?;
        self.get(&format!("/v1/identities/{id}")).await
    }
    pub async fn import_managed_identity(
        &self,
        input: &IdentityImport,
    ) -> anyhow::Result<ManagedIdentity> {
        input.validate()?;
        self.post("/v1/identities/import", input).await
    }
    pub async fn validate_managed_identity(
        &self,
        input: &IdentityImport,
    ) -> anyhow::Result<IdentityImportPreview> {
        input.validate()?;
        self.post("/v1/identities/validate", input).await
    }
    pub async fn update_managed_identity(
        &self,
        id: &str,
        input: &IdentityUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        ensure_identity_id(id)?;
        self.request("PATCH", &format!("/v1/identities/{id}"), Some(input))
            .await
    }
    pub async fn rotate_managed_identity(
        &self,
        id: &str,
        input: &IdentityRotate,
    ) -> anyhow::Result<ManagedIdentity> {
        ensure_identity_id(id)?;
        input.material.validate()?;
        self.post(&format!("/v1/identities/{id}/rotate"), input)
            .await
    }
    pub async fn certify_managed_identity(
        &self,
        id: &str,
        input: &IdentityCertificateUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        ensure_identity_id(id)?;
        input.validate()?;
        self.post(&format!("/v1/identities/{id}/certificate"), input)
            .await
    }
    pub async fn delete_managed_identity(&self, id: &str) -> anyhow::Result<()> {
        ensure_identity_id(id)?;
        self.delete(&format!("/v1/identities/{id}")).await?;
        Ok(())
    }
    pub async fn unlock_managed_identity(
        &self,
        id: &str,
        input: &IdentityUnlock,
    ) -> anyhow::Result<()> {
        ensure_identity_id(id)?;
        input.validate()?;
        self.post::<serde_json::Value>(&format!("/v1/identities/{id}/unlock"), input)
            .await?;
        Ok(())
    }
    pub async fn lock_managed_identity(
        &self,
        id: &str,
        input: &IdentityLock,
    ) -> anyhow::Result<()> {
        ensure_identity_id(id)?;
        self.post::<serde_json::Value>(&format!("/v1/identities/{id}/lock"), input)
            .await?;
        Ok(())
    }
    pub async fn managed_identity_usage(&self, id: &str) -> anyhow::Result<Vec<IdentityUsage>> {
        ensure_identity_id(id)?;
        self.get(&format!("/v1/identities/{id}/usage")).await
    }
    pub async fn check_managed_identity(
        &self,
        id: &str,
        input: &IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        ensure_identity_id(id)?;
        self.post(&format!("/v1/identities/{id}/check"), input)
            .await
    }
    pub async fn vm_identity_bindings(&self, vm: &str) -> anyhow::Result<VmIdentityBindings> {
        ensure_identity_id(vm)?;
        self.get(&format!("/v1/vms/{vm}/identities")).await
    }
    pub async fn set_vm_identity_bindings(
        &self,
        vm: &str,
        input: &IdentityBindingsUpdate,
    ) -> anyhow::Result<VmIdentityBindings> {
        ensure_identity_id(vm)?;
        self.request("PUT", &format!("/v1/vms/{vm}/identities"), Some(input))
            .await
    }
    pub async fn server_trusts(&self) -> anyhow::Result<Vec<ServerTrust>> {
        self.get("/v1/server-trust").await
    }
    pub async fn server_trust(&self, id: &str) -> anyhow::Result<ServerTrust> {
        ensure_identity_id(id)?;
        self.get(&format!("/v1/server-trust/{id}")).await
    }
    pub async fn create_server_trust(&self, input: &TrustInput) -> anyhow::Result<ServerTrust> {
        input.validate()?;
        self.post("/v1/server-trust", input).await
    }
    pub async fn update_server_trust(
        &self,
        id: &str,
        input: &TrustUpdate,
    ) -> anyhow::Result<ServerTrust> {
        ensure_identity_id(id)?;
        input.input.validate()?;
        self.request("PUT", &format!("/v1/server-trust/{id}"), Some(input))
            .await
    }
    pub async fn delete_server_trust(&self, id: &str) -> anyhow::Result<()> {
        ensure_identity_id(id)?;
        self.delete(&format!("/v1/server-trust/{id}")).await?;
        Ok(())
    }
}
