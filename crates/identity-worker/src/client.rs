use crate::Channel;
use firemage_worker_sandbox::{LaunchConfig, WorkerProcess, WorkerProgram};
use std::{
    os::{
        fd::AsRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

static SLOTS: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
struct Process {
    worker: Option<WorkerProcess>,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}
impl Process {
    async fn reap(mut self) {
        let worker = self.worker.take();
        let permit = self.permit.take();
        let _ = tokio::task::spawn_blocking(move || {
            drop(worker);
            drop(permit);
        })
        .await;
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let permit = self.permit.take();
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn_blocking(move || {
                    drop(worker);
                    drop(permit);
                });
            } else {
                let _ = std::thread::Builder::new()
                    .name("credential-reaper".into())
                    .spawn(move || {
                        drop(worker);
                        drop(permit);
                    });
            }
        }
    }
}
#[derive(Default)]
struct Completion {
    finished: AtomicBool,
    notify: tokio::sync::Notify,
}
struct Inner {
    completion: Arc<Completion>,
    channel: Arc<Channel>,
    events: tokio::sync::broadcast::Sender<crate::Event>,
    process: Mutex<Option<Process>>,
    cancel: CancellationToken,
}
#[derive(Clone)]
pub struct Worker(Arc<Inner>);
impl Worker {
    pub async fn launch(
        uid: u32,
        gid: u32,
        label: String,
        program: WorkerProgram,
        encoded: Zeroizing<Vec<u8>>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            uid > 0 && gid > 0,
            "credential workers require a non-root identity"
        );
        anyhow::ensure!(
            encoded.len() <= 3 * 1024 * 1024,
            "credential initialization exceeds 3 MiB"
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        let canceled = CancellationToken::new();
        let _startup = canceled.clone().drop_guard();
        let permit = SLOTS
            .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(64)))
            .clone()
            .try_acquire_owned()
            .map_err(|_| anyhow::anyhow!("credential worker capacity is busy"))?;
        let (parent, worker) = UnixDatagram::pair()?;
        let (initial, child_initial) = UnixStream::pair()?;
        initial.set_nonblocking(true)?;
        let config = LaunchConfig {
            uid,
            gid,
            program,
            cgroup_fd: None,
            label: firemage_logging::WorkerLabel {
                kind: "credential",
                id: label,
            },
        };
        let process = tokio::time::timeout_at(
            deadline,
            tokio::task::spawn_blocking(firemage_trace_context::in_current_context_blocking(
                move || {
                    let worker = firemage_worker_sandbox::launch(&config, &worker, None)?;
                    if canceled.is_cancelled() {
                        drop(worker);
                        return Err(std::io::Error::other("credential startup canceled"));
                    }
                    Ok::<_, std::io::Error>(Process {
                        worker: Some(worker),
                        permit: Some(permit),
                    })
                },
            )),
        )
        .await
        .map_err(|_| anyhow::anyhow!("credential startup exceeded 15 seconds"))???;
        let channel = Arc::new(Channel::new(parent)?);
        let mut initial = tokio::net::UnixStream::from_std(initial)?;
        let setup = async {
            channel
                .send(b"initialize-v1", Some(child_initial.as_raw_fd()))
                .await?;
            drop(child_initial);
            initial.write_u32(encoded.len() as u32).await?;
            initial.write_all(&encoded).await?;
            let (reply, fd) = channel.receive().await?;
            anyhow::ensure!(
                reply == b"ready-v1" && fd.is_none(),
                "SSH credential worker failed to initialize"
            );
            anyhow::Ok(())
        };
        if let Err(error) = tokio::time::timeout_at(deadline, setup)
            .await
            .map_err(|_| anyhow::anyhow!("SSH worker startup exceeded 15 seconds"))
            .and_then(|value| value)
        {
            process.reap().await;
            return Err(error);
        }
        let (events, _) = tokio::sync::broadcast::channel(64);
        let worker = Self(Arc::new(Inner {
            channel: channel.clone(),
            events: events.clone(),
            completion: Default::default(),
            process: Mutex::new(Some(process)),
            cancel: CancellationToken::new(),
        }));
        let cancel = worker.0.cancel.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {_=cancel.cancelled()=>break,result=channel.receive()=>{let Ok((bytes,fd))=result else{break;};if fd.is_some(){break;}let Ok(event)=serde_json::from_slice::<crate::Event>(&bytes) else{break;};if !event.is_valid(){break;}let _=events.send(event);}}
            }
        });
        Ok(worker)
    }
    pub fn events(&self) -> tokio::sync::broadcast::Receiver<crate::Event> {
        self.0.events.subscribe()
    }
    pub fn is_alive(&self) -> bool {
        !self.0.cancel.is_cancelled()
            && self
                .0
                .process
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_mut()
                .and_then(|process| process.worker.as_mut())
                .is_some_and(|worker| matches!(worker.try_wait(), Ok(None)))
    }
    pub async fn send(&self, message: &[u8], descriptor: std::os::fd::RawFd) -> anyhow::Result<()> {
        self.send_fds(message, &[descriptor]).await
    }
    pub async fn send_fds(
        &self,
        message: &[u8],
        descriptors: &[std::os::fd::RawFd],
    ) -> anyhow::Result<()> {
        anyhow::ensure!(self.is_alive(), "credential worker is unavailable");
        tokio::select! {
            _=self.0.cancel.cancelled()=>anyhow::bail!("credential was revoked"),
            result=tokio::time::timeout(Duration::from_secs(2),self.0.channel.send_fds(message,descriptors))=>{result??;}
        }
        anyhow::ensure!(!self.0.cancel.is_cancelled(), "credential was revoked");
        Ok(())
    }
    pub async fn stop(&self) {
        self.0.cancel.cancel();
        let process = self
            .0
            .process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(mut process) = process {
            let worker = process.worker.take();
            let permit = process.permit.take();
            let completion = self.0.completion.clone();
            tokio::task::spawn_blocking(move || {
                drop(worker);
                drop(permit);
                completion.finished.store(true, Ordering::Release);
                completion.notify.notify_waiters();
            });
        }
        loop {
            let notified = self.0.completion.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.0.completion.finished.load(Ordering::Acquire) {
                break;
            }
            notified.await;
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod tests;
