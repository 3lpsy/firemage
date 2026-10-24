use crate::login;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Shared handler state: the runtime plus server-only caches and budgets.
#[derive(Clone)]
pub struct App {
    pub(crate) updates: crate::update_install::UpdateController,
    pub(crate) update_checks: Arc<tokio::sync::Mutex<Option<crate::updater::Checked>>>,
    pub(crate) remote_mounts: crate::mounts::RemoteMounts,
    pub runtime: firemage_runtime::Runtime,
    pub management: Arc<firemage_config::ManagedConfig>,
    pub(crate) started: std::time::Instant,
    pub(crate) shell: crate::web_shell::ShellState,
    pub(crate) browser: crate::browser::BrowserState,
    pub(crate) login_budget: Arc<Mutex<login::LoginBudget>>,
    pub(crate) dummy_hash: Arc<String>,
    pub(crate) password_slots: Arc<tokio::sync::Semaphore>,
}
impl App {
    pub fn new(runtime: firemage_runtime::Runtime) -> anyhow::Result<Self> {
        Ok(Self {
            updates: Default::default(),
            update_checks: Default::default(),
            remote_mounts: Default::default(),
            management: Arc::new(firemage_config::ManagedConfig::new(
                None,
                runtime.config.clone(),
                runtime.config.clone(),
            )),
            started: std::time::Instant::now(),
            browser: Default::default(),
            shell: Default::default(),
            runtime,
            login_budget: Arc::new(Mutex::new(login::LoginBudget::new())),
            password_slots: Arc::new(tokio::sync::Semaphore::new(4)),
            dummy_hash: Arc::new(firemage_auth::hash_password(
                "invalid-placeholder-password",
            )?),
        })
    }
}
