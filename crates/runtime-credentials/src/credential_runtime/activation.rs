use super::{launch::Activation, state::Unlocked};
use crate::CredentialRuntime;
use firemage_wire::*;
use std::collections::BTreeMap;

impl CredentialRuntime {
    pub(super) async fn refresh_credentials_vm(
        &self,
        snapshot: &firemage_orm::vms::Model,
        unlocked: Option<Unlocked<'_>>,
    ) {
        let token = self
            .credential_runtime
            .runs
            .lock()
            .await
            .get(&snapshot.id)
            .cloned();
        let Some(token) = token.filter(|token| !token.is_cancelled()) else {
            return;
        };
        let Ok(vm) = firemage_queries::vm(self.db(), &snapshot.owner_id, &snapshot.id).await else {
            return;
        };
        if vm.state != "running" || vm.process_start != snapshot.process_start {
            return;
        }
        let Some((pid, start)) = vm.pid.zip(vm.process_start.as_deref()) else {
            return;
        };
        if !firemage_runtime_process::is_alive(pid, start) {
            return;
        }
        if !firemage_runtime_process::from_socket(&vm.socket)
            .await
            .is_ok_and(|actual| actual.0 == pid && actual.1 == start)
        {
            return;
        }
        if self.host.ensure_resource_owner(&vm.owner_id).await.is_err() {
            return;
        }
        let Ok(spec) = serde_json::from_str::<VmSpec>(&vm.spec) else {
            return;
        };
        let Ok((revision, bindings)) =
            firemage_queries::identity_bindings(self.db(), &vm.owner_id, &vm.id).await
        else {
            return;
        };
        let mut groups = BTreeMap::<(String, bool), Vec<(String, IdentityBindingInput)>>::new();
        for binding in bindings {
            let Ok(input) = serde_json::from_str::<IdentityBindingInput>(&binding.spec) else {
                continue;
            };
            if input.enabled {
                groups
                    .entry((
                        input.identity_id.clone(),
                        input.ssh.as_ref().is_none_or(|ssh| ssh.require_host_bound),
                    ))
                    .or_default()
                    .push((binding.id, input));
            }
        }
        for ((identity, strict), bindings) in groups {
            if token.is_cancelled() {
                break;
            }
            let _group = self
                .lock(&format!(
                    "credential-worker:{}:{}:{}",
                    vm.id, identity, strict
                ))
                .await;
            let canonical = unlocked.filter(|key| key.identity == identity);
            if canonical.is_none()
                && self
                    .credential_runtime
                    .locked
                    .lock()
                    .await
                    .contains(&(vm.id.clone(), identity.clone()))
            {
                continue;
            }
            let result = self
                .activate_credential(
                    &vm,
                    &spec,
                    Activation {
                        id: &identity,
                        strict,
                        revision,
                        bindings,
                        unlocked: canonical,
                    },
                )
                .await;
            match result {
                Ok(Some(active)) => {
                    let catalog = self.lock("managed-identities").await;
                    if token.is_cancelled()
                        || self.ensure_credential_publication(&active).await.is_err()
                    {
                        drop(catalog);
                        active.worker.stop().await;
                        continue;
                    }
                    let inserted = self.insert_credential_worker(&vm, &token, active).await;
                    drop(catalog);
                    if !inserted {
                        continue;
                    }
                    self.credential_runtime.failures.lock().await.remove(&(
                        vm.id.clone(),
                        identity.clone(),
                        strict,
                    ));
                }
                Ok(None) => {}
                Err(error) => {
                    let detail = error.to_string().chars().take(512).collect::<String>();
                    let mut failures = self.credential_runtime.failures.lock().await;
                    // The loop retries every 5 s; only a new or changed failure is logged.
                    let key = (vm.id.clone(), identity.clone(), strict);
                    if failures
                        .get(&key)
                        .is_none_or(|failure| failure.detail != detail)
                    {
                        tracing::warn!(vm=%vm.id,identity=%identity,error=%detail,"credential activation failed");
                    }
                    failures.insert(
                        key,
                        super::state::Failure {
                            projection: false,
                            detail,
                            status: if error.is::<super::state::Capacity>() {
                                IdentityStatus::WaitingForCapacity
                            } else if error.is::<super::admission::UnlockFailure>() {
                                IdentityStatus::Locked
                            } else {
                                IdentityStatus::Unavailable
                            },
                            next_retry_at: Some(firemage_queries::now() + 5),
                        },
                    );
                }
            }
        }
        if !token.is_cancelled()
            && let Err(error) = self
                .publish_credential_access(&vm, &spec, revision, token.clone())
                .await
        {
            let detail: String = error.to_string().chars().take(512).collect();
            let is_repeat = self.credential_runtime.failures.lock().await.iter().any(
                |((id, _, _), failure)| {
                    id == &vm.id && failure.projection && failure.detail == detail
                },
            );
            if !is_repeat {
                tracing::warn!(vm=%vm.id,%error,"credential guest access unavailable");
            }
            let (_, bindings) =
                firemage_queries::identity_bindings(self.db(), &vm.owner_id, &vm.id)
                    .await
                    .unwrap_or_default();
            let mut failures = self.credential_runtime.failures.lock().await;
            for binding in bindings {
                let Ok(input) = serde_json::from_str::<IdentityBindingInput>(&binding.spec) else {
                    continue;
                };
                if !input.enabled || input.purpose == IdentityPurpose::HttpsClient {
                    continue;
                }
                failures.insert(
                    (
                        vm.id.clone(),
                        binding.identity_id,
                        input.ssh.as_ref().is_none_or(|ssh| ssh.require_host_bound),
                    ),
                    super::state::Failure {
                        projection: true,
                        detail: detail.clone(),
                        status: IdentityStatus::Unavailable,
                        next_retry_at: Some(firemage_queries::now() + 5),
                    },
                );
            }
            drop(failures);
        }
    }
}
