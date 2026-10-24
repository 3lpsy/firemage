use super::target::Target;
use firemage_runtime::{Runtime, UpdateFreeze};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct UpdateController(Arc<Inner>);
#[derive(Default)]
struct Inner {
    enabled: bool,
    sessions: tokio_util::task::TaskTracker,
    pending: Mutex<Option<Install>>,
    stop: tokio_util::sync::CancellationToken,
}
pub(crate) struct Install {
    // TempPath uses the retained directory fd, so remove it before dropping Target.
    pub(super) staged: tempfile::TempPath,
    pub(super) target: Target,
    pub(super) version: String,
    pub(super) _freeze: UpdateFreeze,
}
pub struct UpdateReservation {
    controller: UpdateController,
    runtime: Runtime,
    freeze: Option<UpdateFreeze>,
    target: Option<Target>,
    journal_created: std::sync::atomic::AtomicBool,
    accepted: bool,
}
impl UpdateController {
    pub(crate) fn enabled() -> Self {
        Self(Arc::new(Inner {
            enabled: true,
            ..Default::default()
        }))
    }
    pub async fn prerequisites(&self, runtime: &Runtime) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.0.enabled {
            problems.push("Updates require the managed server process".into());
        }
        if runtime.config.firemage_guest_bin_path.is_some() || runtime.config.webui_dir.is_some() {
            problems.push("External guest helpers or web assets require a manual update".into());
        }
        let database = runtime.config.database();
        let is_memory_mode = reqwest::Url::parse(&database).ok().is_some_and(|url| {
            url.query_pairs()
                .any(|(name, value)| name == "mode" && value == "memory")
        });
        if !database.starts_with("sqlite:") || database.contains(":memory:") || is_memory_mode {
            problems.push("Updates require a persistent SQLite database".into());
        }
        if let Err(error) = Target::current() {
            problems.push(error.to_string());
        }
        match runtime.update_vm_blockers().await {
            Ok(blockers) => problems.extend(blockers),
            Err(error) => problems.push(error.to_string()),
        }
        problems
    }
    pub async fn begin(&self, runtime: &Runtime) -> anyhow::Result<UpdateReservation> {
        let freeze = runtime.freeze_for_update().await?;
        let problems = self.prerequisites(runtime).await;
        anyhow::ensure!(problems.is_empty(), "{}", problems.join("; "));
        Ok(UpdateReservation {
            controller: self.clone(),
            runtime: runtime.clone(),
            freeze: Some(freeze),
            target: Some(Target::current()?),
            journal_created: Default::default(),
            accepted: false,
        })
    }
    pub(crate) fn token(&self) -> tokio_util::sync::CancellationToken {
        self.0.stop.clone()
    }
    pub(crate) fn session(&self) -> tokio_util::task::task_tracker::TaskTrackerToken {
        self.0.sessions.token()
    }
    pub(crate) async fn drain_sessions(&self) -> anyhow::Result<()> {
        self.0.sessions.close();
        tokio::time::timeout(std::time::Duration::from_secs(15), self.0.sessions.wait()).await?;
        Ok(())
    }
    pub(crate) async fn stopped(&self) {
        self.0.stop.cancelled().await;
    }
    pub(crate) fn is_pending(&self) -> bool {
        self.0.pending.lock().unwrap().is_some()
    }
    pub(crate) fn take(&self) -> Option<Install> {
        self.0.pending.lock().unwrap().take()
    }
    pub fn status(
        &self,
        runtime: &Runtime,
    ) -> anyhow::Result<Option<firemage_engine::UpdateJournal>> {
        firemage_engine::UpdateJournal::read(&runtime.config.data_dir())
    }
}
impl UpdateReservation {
    pub fn stage(&self, version: &str) -> anyhow::Result<tempfile::NamedTempFile> {
        use std::os::unix::fs::MetadataExt;
        let target = self.target.as_ref().unwrap();
        let stage = target.stage()?;
        stage.as_file().sync_all()?;
        target.directory.sync_all()?;
        let metadata = stage.as_file().metadata()?;
        firemage_engine::UpdateJournal {
            version: version.into(),
            executable: target.path.clone(),
            previous: Default::default(),
            backup: Default::default(),
            phase: firemage_engine::UpdatePhase::Downloading,
            message: "Downloading verified update".into(),
            staged: Some(firemage_engine::UpdateStage {
                path: target
                    .path
                    .parent()
                    .unwrap()
                    .join(stage.path().file_name().unwrap()),
                device: metadata.dev(),
                inode: metadata.ino(),
            }),
        }
        .save(&self.runtime.config.data_dir())?;
        self.journal_created
            .store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(stage)
    }
    pub async fn install(
        mut self,
        staged: tempfile::NamedTempFile,
        version: &str,
    ) -> anyhow::Result<()> {
        staged.as_file().sync_all()?;
        let staged = staged.into_temp_path();
        super::preflight::candidate(&staged, version, &self.runtime.config, None).await?;
        self.target.as_ref().unwrap().ensure_current()?;
        let problems = self.runtime.update_vm_blockers().await?;
        anyhow::ensure!(problems.is_empty(), "{}", problems.join("; "));
        let mut pending = self.controller.0.pending.lock().unwrap();
        anyhow::ensure!(pending.is_none(), "another update is pending");
        let mut journal = firemage_engine::UpdateJournal::read(&self.runtime.config.data_dir())?
            .ok_or_else(|| anyhow::anyhow!("download journal is missing"))?;
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(&staged)?;
        anyhow::ensure!(
            journal.version == version
                && journal.staged.as_ref().is_some_and(
                    |saved| saved.device == metadata.dev() && saved.inode == metadata.ino()
                ),
            "staged update journal identity changed"
        );
        journal.phase = firemage_engine::UpdatePhase::Preparing;
        journal.message = "Update accepted; draining server operations".into();
        journal.save(&self.runtime.config.data_dir())?;
        *pending = Some(Install {
            _freeze: self.freeze.take().unwrap(),
            target: self.target.take().unwrap(),
            staged,
            version: version.into(),
        });
        self.accepted = true;
        self.controller.0.stop.cancel();
        Ok(())
    }
}

impl Drop for UpdateReservation {
    fn drop(&mut self) {
        if self
            .journal_created
            .load(std::sync::atomic::Ordering::Relaxed)
            && !self.accepted
            && let Err(error) = firemage_engine::UpdateJournal::fail_before_restart(
                &self.runtime.config.data_dir(),
                "download or preflight did not complete",
            )
        {
            tracing::warn!(%error, "could not record cancelled update");
        }
    }
}
