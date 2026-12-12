use super::state::PublishedProjection;
use crate::CredentialRuntime;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProjectionUpdate {
    Unchanged,
    Pending,
}

impl CredentialRuntime {
    pub(super) async fn is_credential_projection_reconciliation_needed(
        &self,
        vm: &firemage_orm::vms::Model,
        revision: u64,
    ) -> bool {
        self.credential_runtime
            .projections
            .lock()
            .await
            .contains_key(&vm.id)
            || (revision > 0 && self.host.platform().is_managed_control_boot(vm))
    }

    pub(super) async fn ensure_credential_projection_pending(
        &self,
        vm: &str,
        desired: &PublishedProjection,
    ) -> ProjectionUpdate {
        let mut published = self.credential_runtime.projections.lock().await;
        if published.get(vm).and_then(Option::as_ref) == Some(desired) {
            return ProjectionUpdate::Unchanged;
        }
        // Retain cleanup evidence while withdrawing readiness during incomplete publication.
        published.insert(vm.into(), None);
        ProjectionUpdate::Pending
    }
}
