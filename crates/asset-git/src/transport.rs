#![allow(unsafe_code)]
use crate::{
    FetchContext,
    failure::{Cause, Failure},
};
use git2::transport::{Service, SmartSubtransport, SmartSubtransportStream, Transport};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

pub(crate) struct Operation {
    pub context: FetchContext,
    pub handle: tokio::runtime::Handle,
    pub deadline: Instant,
    pub transferred: Arc<AtomicU64>,
    pub expanded: Arc<AtomicU64>,
    pub pack_expanded: Arc<AtomicU64>,
    pub entries: Arc<AtomicU64>,
    pub failure: Arc<Mutex<Option<Failure>>>,
    pub cause: Arc<Mutex<Option<Cause>>>,
}
impl Operation {
    pub fn ensure_active(&self) -> anyhow::Result<()> {
        if Instant::now() >= self.deadline {
            return Err(self.fail(Failure::Deadline));
        }
        self.handle
            .block_on(self.context.client.ensure_authorized())
            .inspect_err(|_| {
                let _ = self.fail(Failure::Authorization);
            })
    }
    pub fn charge(&self, count: usize) -> anyhow::Result<()> {
        let total = self
            .transferred
            .fetch_add(count as u64, Ordering::Relaxed)
            .saturating_add(count as u64);
        if total > self.context.maximum_bytes {
            return Err(self.fail(Failure::TransferLimit));
        }
        self.ensure_active()
    }
    pub fn fail(&self, failure: Failure) -> anyhow::Error {
        self.failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert(failure);
        failure.into()
    }
    /// The first cause wins, and a recorded category already says more than any cause.
    pub fn record(&self, cause: Cause) {
        if self
            .failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none()
        {
            self.cause
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_or_insert(cause);
        }
    }
    /// The public text, carrying a recorded cause, over libgit2's class and code.
    pub fn fetch_error(&self, error: &git2::Error) -> anyhow::Error {
        let _ = self.ensure_active();
        let libgit2 = crate::failure::libgit2(error);
        let failure = *self
            .failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let cause = self
            .cause
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        // The remote or the route to it failed, whatever the cause: the request itself was sound.
        let error = match (failure, cause) {
            (Some(failure), Some(cause)) => libgit2.context(cause.to_string()).context(failure),
            (Some(failure), None) => libgit2.context(failure),
            (None, Some(cause)) => libgit2.context(format!("Git fetch failed: {cause}")),
            (None, None) => {
                libgit2.context("Git fetch failed; check source, ref, credentials and host trust")
            }
        };
        firemage_errors::mark(firemage_errors::Kind::Upstream, error)
    }
}
#[derive(Clone)]
struct Binding {
    operation: Arc<Operation>,
    url: String,
    is_https: bool,
}
fn bindings() -> &'static Mutex<HashMap<String, Binding>> {
    static BINDINGS: OnceLock<Mutex<HashMap<String, Binding>>> = OnceLock::new();
    BINDINGS.get_or_init(Default::default)
}
struct Adapter(Binding);
impl SmartSubtransport for Adapter {
    fn action(
        &self,
        _: &str,
        action: Service,
    ) -> Result<Box<dyn SmartSubtransportStream>, git2::Error> {
        self.0.operation.ensure_active().map_err(error)?;
        match action {
            Service::UploadPackLs | Service::UploadPack => {}
            _ => return Err(git2::Error::from_str("Git asset transport is read-only")),
        }
        if self.0.is_https {
            Ok(Box::new(crate::http::Rpc::new(
                self.0.operation.clone(),
                &self.0.url,
                action == Service::UploadPackLs,
            )))
        } else {
            crate::ssh::connect(self.0.operation.clone(), &self.0.url)
                .map(|stream| Box::new(stream) as _)
                .map_err(|failure| {
                    self.0.operation.record(Cause::transport(&failure, false));
                    error(failure)
                })
        }
    }
    fn close(&self) -> Result<(), git2::Error> {
        Ok(())
    }
}
fn error(_: impl std::fmt::Display) -> git2::Error {
    git2::Error::from_str("authorized Git transport failed")
}

pub(crate) struct Registration {
    pub url: String,
}
impl Drop for Registration {
    fn drop(&mut self) {
        bindings()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.url);
    }
}
pub(crate) fn register(operation: Arc<Operation>, url: &str) -> anyhow::Result<Registration> {
    static INIT: OnceLock<Result<tempfile::TempDir, String>> = OnceLock::new();
    INIT.get_or_init(|| {
        let setup = || -> anyhow::Result<tempfile::TempDir> {
            let empty = tempfile::tempdir()?;
            // This crate is the sole libgit2 user; initialize its process-wide configuration once.
            unsafe {
                for level in [
                    git2::ConfigLevel::System,
                    git2::ConfigLevel::Global,
                    git2::ConfigLevel::XDG,
                    git2::ConfigLevel::ProgramData,
                ] {
                    git2::opts::set_search_path(level, empty.path())?;
                }
                for scheme in ["firemage-https", "firemage-ssh"] {
                    git2::transport::register(scheme, |remote| {
                        let key = remote.url().ok_or_else(|| {
                            git2::Error::from_str("missing Git transport binding")
                        })?;
                        let binding = bindings()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .get(key)
                            .cloned()
                            .ok_or_else(|| {
                                git2::Error::from_str("Git transport binding expired")
                            })?;
                        Transport::smart(remote, binding.is_https, Adapter(binding))
                    })?;
                }
            }
            Ok(empty)
        };
        setup().map_err(|_| "Git transport initialization failed".into())
    })
    .as_ref()
    .map_err(|error| anyhow::anyhow!(error.clone()))?;
    let is_https = match url::Url::parse(url)?.scheme() {
        "https" => true,
        "ssh" => false,
        _ => return Err(firemage_errors::invalid!("unsupported Git transport")),
    };
    let scheme = if is_https {
        "firemage-https"
    } else {
        "firemage-ssh"
    };
    let internal = format!("{scheme}://{}", uuid::Uuid::new_v4());
    bindings()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            internal.clone(),
            Binding {
                operation,
                url: url.into(),
                is_https,
            },
        );
    Ok(Registration { url: internal })
}
pub(crate) fn operation(mut context: FetchContext) -> Arc<Operation> {
    let deadline = Instant::now()
        + context
            .maximum_duration
            .min(std::time::Duration::from_secs(600));
    context.client = context
        .client
        .with_deadline(tokio::time::Instant::from_std(deadline));
    Arc::new(Operation {
        context,
        handle: tokio::runtime::Handle::current(),
        deadline,
        transferred: Arc::new(AtomicU64::new(0)),
        expanded: Arc::new(AtomicU64::new(0)),
        pack_expanded: Arc::new(AtomicU64::new(0)),
        entries: Arc::new(AtomicU64::new(0)),
        failure: Default::default(),
        cause: Default::default(),
    })
}
