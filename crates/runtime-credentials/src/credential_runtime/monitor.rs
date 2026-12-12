use super::state::Worker;
use crate::CredentialRuntime;
use firemage_wire::*;
impl CredentialRuntime {
    pub(super) fn observe_credential_worker(
        &self,
        vm: &firemage_orm::vms::Model,
        identity: &ManagedIdentity,
        worker: &Worker,
        run: Option<String>,
        expires_at: Option<std::time::Instant>,
        trust_generations: std::collections::HashMap<String, u64>,
    ) {
        let runtime = self.clone();
        let vm = vm.clone();
        let identity = identity.clone();
        let worker = worker.clone();
        let cancel = tokio_util::sync::CancellationToken::new();
        if let Worker::Ssh(worker) = &worker {
            let events = worker.events();
            let (runtime, vm, identity, run, cancel) = (
                runtime.clone(),
                vm.clone(),
                identity.clone(),
                run.clone(),
                cancel.clone(),
            );
            tokio::spawn(async move {
                runtime
                    .retain_credential_operations(
                        vm,
                        identity,
                        run,
                        trust_generations,
                        events,
                        cancel,
                    )
                    .await;
            });
        }
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            runtime.credential_lifecycle_event(
                &vm,
                &identity,
                run.clone(),
                "worker_started",
                "Credential worker started.",
                0,
            );
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            let reason = loop {
                tokio::select! {
                    _=async {if let Some(deadline)=expires_at {tokio::time::sleep_until(deadline.into()).await}else{std::future::pending().await}}=>{worker.stop().await;break "unlock_expired";}
                    _=interval.tick()=>{
                        if !worker.is_alive(){worker.stop().await;break "worker_exited";}
                        if identity.active.certificate.as_ref().is_some_and(|cert|cert.valid_before<=firemage_queries::now()){worker.stop().await;break "certificate_expired";}
                        if !vm.pid.zip(vm.process_start.as_deref()).is_some_and(|(pid,start)|firemage_runtime_process::is_alive(pid,start)) {worker.stop().await;break "vm_exited";}
                    }
                }
            };
            cancel.cancel();
            runtime.credential_lifecycle_event(&vm,&identity,run,reason,match reason {"unlock_expired"=>"Credential unlock expired; the worker was stopped.","certificate_expired"=>"Certificate expired; the worker was stopped.","vm_exited"=>"VM exited; the worker was stopped.",_=>"Credential worker exited; managed credentials can recover automatically, manual credentials require unlock."},started.elapsed().as_millis().min(u64::MAX as u128) as u64);
        });
    }
    fn credential_lifecycle_event(
        &self,
        vm: &firemage_orm::vms::Model,
        identity: &ManagedIdentity,
        run: Option<String>,
        reason: &str,
        message: &str,
        duration_ms: u64,
    ) {
        let event = IdentityEvent {
            id: uuid::Uuid::new_v4().to_string(),
            occurred_at: firemage_queries::now(),
            identity_id: Some(identity.id.clone()),
            identity_alias: Some(identity.alias.clone()),
            vm_id: Some(vm.id.clone()),
            run_id: run,
            actor_id: None,
            purpose: Some(identity.purpose),
            generation: identity.generation,
            action: "worker_lifecycle".into(),
            outcome: "observed".into(),
            reason: reason.into(),
            message: message.into(),
            fingerprint: Some(identity.active.fingerprint.clone()),
            remote_user: None,
            host_fingerprint: None,
            require_host_bound: None,
            destination_verified: false,
            duration_ms,
            repeated: 1,
        };
        self.queue_credential_event(vm.owner_id.clone(), event);
    }
    pub(super) fn queue_credential_event(&self, owner: String, event: IdentityEvent) {
        super::observations::queue(self.db().clone(), owner, event);
    }
    async fn retain_credential_operations(
        &self,
        vm: firemage_orm::vms::Model,
        identity: ManagedIdentity,
        run: Option<String>,
        trusts: std::collections::HashMap<String, u64>,
        mut events: tokio::sync::broadcast::Receiver<firemage_identity_worker::Event>,
        cancel: tokio_util::sync::CancellationToken,
    ) {
        let mut repeats = std::collections::HashMap::<String, (std::time::Instant, u64)>::new();
        loop {
            let event = tokio::select! {_=cancel.cancelled()=>break,event=events.recv()=>match event {Ok(event)=>event,Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>continue,Err(_)=>break}};
            let key = format!(
                "{}:{:?}:{}:{:?}",
                event.binding, event.action, event.allowed, event.reason
            );
            let count = repeats.entry(key).or_insert((
                std::time::Instant::now() - std::time::Duration::from_secs(10),
                0,
            ));
            count.1 += 1;
            if count.0.elapsed() < std::time::Duration::from_secs(1) {
                continue;
            }
            count.0 = std::time::Instant::now();
            let repeated = std::mem::take(&mut count.1);
            let action = match event.action {
                firemage_identity_worker::Action::Sign => "ssh_sign",
                firemage_identity_worker::Action::SessionBind => "ssh_session_bind",
            };
            let (reason, message) = event.reason.description();
            if matches!(event.action, firemage_identity_worker::Action::SessionBind)
                && (event.allowed
                    || matches!(
                        event.reason,
                        firemage_identity_worker::Reason::HostNotApproved
                            | firemage_identity_worker::Reason::HostCertificateInvalid
                    ))
                && let Some(fingerprint) = &event.host_fingerprint
            {
                let observed = self.observe_credential_host(
                    &vm.owner_id,
                    &vm.id,
                    &event.binding,
                    &trusts,
                    fingerprint,
                    event.allowed,
                );
                tokio::select! {_=cancel.cancelled()=>break,_=observed=>{}}
            }
            tracing::info!(vm=%vm.id,identity=%identity.id,binding=%event.binding,action,allowed=event.allowed,reason,remote_user=event.remote_user.as_deref(),destination_verified=event.destination_verified,duration_ms=event.duration_ms,queue_wait_ms=event.queue_wait_ms,repeated,"credential operation");
            let observation = IdentityEvent {
                id: uuid::Uuid::new_v4().to_string(),
                occurred_at: firemage_queries::now(),
                identity_id: Some(identity.id.clone()),
                identity_alias: Some(identity.alias.clone()),
                vm_id: Some(vm.id.clone()),
                run_id: run.clone(),
                actor_id: None,
                purpose: Some(identity.purpose),
                generation: identity.generation,
                action: action.into(),
                outcome: if event.allowed { "allowed" } else { "denied" }.into(),
                reason: reason.into(),
                message: message.into(),
                fingerprint: Some(identity.active.fingerprint.clone()),
                remote_user: event.remote_user,
                host_fingerprint: event.host_fingerprint,
                require_host_bound: Some(event.require_host_bound),
                destination_verified: event.destination_verified,
                duration_ms: event.duration_ms,
                repeated,
            };
            self.queue_credential_event(vm.owner_id.clone(), observation);
        }
    }
}
