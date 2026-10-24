use crate::Runtime;
use std::sync::Arc;

impl Runtime {
    pub(crate) fn cancel_mount_admissions(&self, id: &str) {
        if let Some(token) = self
            .mount_start_tokens
            .lock()
            .expect("mount start tokens")
            .get(id)
        {
            token.cancel();
        }
        if let Some(supervisor) = self
            .mount_supervisors
            .lock()
            .expect("mount supervisors")
            .get(id)
        {
            supervisor.cancelled.cancel();
        }
    }

    pub(crate) fn cancel_mount_attachment(&self, vm: &str, mount: &str) {
        if let Some(supervisor) = self
            .mount_supervisors
            .lock()
            .expect("mount supervisors")
            .get(vm)
            && let Some(token) = supervisor
                .bindings
                .lock()
                .expect("mount binding admissions")
                .get(mount)
        {
            token.cancel();
        }
    }
    // Joining setup tasks and independently fencing data writers precede lifecycle completion.
    pub(crate) async fn stop_mount_supervisor(&self, id: &str) -> anyhow::Result<()> {
        self.cancel_mount_admissions(id);
        let supervisor = self
            .mount_supervisors
            .lock()
            .expect("mount supervisors")
            .get(id)
            .cloned();
        if let Some(supervisor) = supervisor {
            let mut task = supervisor.task.lock().await;
            if let Some(running) = task.as_mut() {
                let result = tokio::time::timeout(std::time::Duration::from_secs(3), running).await;
                if let Ok(result) = result {
                    if !matches!(result, Ok(Ok(()))) {
                        tracing::warn!(
                            vm = id,
                            "mount controller ended before clean task completion; fencing its writers"
                        );
                    }
                    task.take();
                }
            }
            // Every guest lease is independently fenced; canceled setup cannot insert one.
            self.fence_mount_transfers(id, None).await?;
            let removed = {
                let mut supervisors = self.mount_supervisors.lock().expect("mount supervisors");
                if supervisors
                    .get(id)
                    .is_some_and(|current| Arc::ptr_eq(current, &supervisor))
                {
                    supervisors.remove(id)
                } else {
                    None
                }
            };
            if let Some(mut running) = task.take() {
                tokio::spawn(async move {
                    let _ = (&mut running).await;
                    drop(removed);
                });
            }
            Ok(())
        } else {
            self.fence_mount_transfers(id, None).await
        }
    }

    pub(crate) async fn shutdown_mount_supervisors(&self) -> anyhow::Result<()> {
        let ids = self
            .mount_supervisors
            .lock()
            .expect("mount supervisors")
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for id in &ids {
            self.cancel_mount_admissions(id);
        }
        let mut failure = None;
        for id in ids {
            if let Err(error) = self.stop_mount_supervisor(&id).await {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
