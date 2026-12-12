use crate::backend::Backend;
use firemage_wire::*;

impl Backend {
    pub async fn managed_identities(&self) -> anyhow::Result<Vec<ManagedIdentity>> {
        match self {
            Self::Remote(client) => client.managed_identities().await,
            Self::Direct(direct) => direct.runtime().managed_identities(&direct.owner).await,
        }
    }
    pub async fn managed_identity(&self, id: &str) -> anyhow::Result<ManagedIdentity> {
        match self {
            Self::Remote(client) => client.managed_identity(id).await,
            Self::Direct(direct) => direct.runtime().managed_identity(&direct.owner, id).await,
        }
    }
    pub async fn import_managed_identity(
        &self,
        input: IdentityImport,
    ) -> anyhow::Result<ManagedIdentity> {
        match self {
            Self::Remote(client) => client.import_managed_identity(&input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .import_managed_identity(&direct.owner, input)
                    .await?;
                direct.record("identity.import", &result.id).await?;
                Ok(result)
            }
        }
    }
    pub async fn validate_managed_identity(
        &self,
        input: IdentityImport,
    ) -> anyhow::Result<IdentityImportPreview> {
        match self {
            Self::Remote(client) => client.validate_managed_identity(&input).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .validate_managed_identity(&direct.owner, input)
                    .await
            }
        }
    }
    pub async fn update_managed_identity(
        &self,
        id: &str,
        input: IdentityUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        match self {
            Self::Remote(client) => client.update_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .update_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.update", id).await?;
                Ok(result)
            }
        }
    }
    pub async fn rotate_managed_identity(
        &self,
        id: &str,
        input: IdentityRotate,
    ) -> anyhow::Result<ManagedIdentity> {
        match self {
            Self::Remote(client) => client.rotate_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .rotate_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.rotate", id).await?;
                Ok(result)
            }
        }
    }
    pub async fn certify_managed_identity(
        &self,
        id: &str,
        input: IdentityCertificateUpdate,
    ) -> anyhow::Result<ManagedIdentity> {
        match self {
            Self::Remote(client) => client.certify_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .certify_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.certificate", id).await?;
                Ok(result)
            }
        }
    }
    pub async fn delete_managed_identity(&self, id: &str) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.delete_managed_identity(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .delete_managed_identity(&direct.owner, id)
                    .await?;
                direct.record("identity.delete", id).await?;
                Ok(())
            }
        }
    }
    pub async fn unlock_managed_identity(
        &self,
        id: &str,
        input: IdentityUnlock,
    ) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.unlock_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .unlock_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.unlock", id).await?;
                Ok(())
            }
        }
    }
    pub async fn lock_managed_identity(&self, id: &str, input: IdentityLock) -> anyhow::Result<()> {
        match self {
            Self::Remote(client) => client.lock_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .lock_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.lock", id).await?;
                Ok(())
            }
        }
    }
    pub async fn managed_identity_usage(&self, id: &str) -> anyhow::Result<Vec<IdentityUsage>> {
        match self {
            Self::Remote(client) => client.managed_identity_usage(id).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .managed_identity_usage(&direct.owner, id)
                    .await
            }
        }
    }
    pub async fn check_managed_identity(
        &self,
        id: &str,
        input: IdentityCheck,
    ) -> anyhow::Result<IdentityCheckResult> {
        match self {
            Self::Remote(client) => client.check_managed_identity(id, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .check_managed_identity(&direct.owner, id, input)
                    .await?;
                direct.record("identity.check", id).await?;
                Ok(result)
            }
        }
    }
    pub async fn vm_identity_bindings(&self, vm: &str) -> anyhow::Result<VmIdentityBindings> {
        match self {
            Self::Remote(client) => client.vm_identity_bindings(vm).await,
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .vm_identity_bindings(&direct.owner, vm)
                    .await
            }
        }
    }
    pub async fn set_vm_identity_bindings(
        &self,
        vm: &str,
        input: IdentityBindingsUpdate,
    ) -> anyhow::Result<VmIdentityBindings> {
        match self {
            Self::Remote(client) => client.set_vm_identity_bindings(vm, &input).await,
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .set_vm_identity_bindings(&direct.owner, vm, input)
                    .await?;
                direct.record("identity.bindings", vm).await?;
                Ok(result)
            }
        }
    }
}
