use firemage_guest_protocol::TerminalConfig;
use firemage_guest_session::{
    listener::Listener,
    session::{Limits, Overlay, Registry},
};
use std::{
    io,
    sync::{Arc, Mutex},
};

pub(super) struct Terminal {
    state: Arc<Mutex<Option<Arc<Registry>>>>,
    config: Option<TerminalConfig>,
    pub(super) available: bool,
    /// Host-pushed hardware variables, shared with every registry this terminal creates.
    pub(super) overlay: Arc<Overlay>,
}
impl Terminal {
    #[cfg(test)]
    pub(super) fn unavailable() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
            config: None,
            available: false,
            overlay: Arc::default(),
        }
    }
    pub(super) fn new() -> Self {
        let state: Arc<Mutex<Option<Arc<Registry>>>> = Arc::new(Mutex::new(None));
        let ready = firemage_guest_session::listener::ensure_pidfd()
            .and_then(|()| firemage_guest_session::session::open_pty(24, 80).map(drop))
            .and_then(|()| Listener::bind(firemage_guest_control_protocol::TERMINAL_PORT, 16));
        let available = match ready {
            Ok(listener) => {
                let shared = state.clone();
                std::thread::Builder::new()
                    .name("terminal-listener".into())
                    .spawn(move || {
                        let _ = listener.serve("web-shell", None, move |socket, permit| {
                            let registry = shared
                                .lock()
                                .map_err(|_| io::Error::other("terminal lock failed"))?
                                .clone()
                                .ok_or_else(|| io::Error::other("terminal is disabled"))?;
                            firemage_guest_session::session::handler(registry)(socket, permit)
                        });
                    })
                    .is_ok()
            }
            Err(_) => false,
        };
        Self {
            state,
            config: None,
            available,
            overlay: Arc::default(),
        }
    }
    pub(super) fn is_enabled(&self) -> bool {
        self.config.is_some()
    }
    pub(super) fn apply(&mut self, config: Option<TerminalConfig>) -> io::Result<()> {
        if config == self.config {
            return Ok(());
        }
        if let Some(config) = config {
            config.validate()?;
            if !self.available {
                return Err(io::Error::other(
                    "terminal listener, PTY or pidfd is unavailable",
                ));
            }
            if self.config.is_some() {
                return Err(io::Error::other("terminal limits require a restart"));
            }
            let registry =
                Registry::with_overlay(Limits::from_config(&config), self.overlay.clone());
            if let Some(main) = registry.limits.main {
                firemage_guest_workload::directory("/run/firemage-shell", true)?;
                firemage_guest_session::main_session::listen(
                    registry.clone(),
                    firemage_guest_session::main_session::Registration {
                        socket: firemage_guest_protocol::MAIN_SOCKET.into(),
                        peer_uid: 0,
                        console: main.serial.then(|| "/dev/console".into()),
                    },
                )?;
            }
            *self
                .state
                .lock()
                .map_err(|_| io::Error::other("terminal lock failed"))? = Some(registry);
            self.config = Some(config);
        } else {
            let registry = self
                .state
                .lock()
                .map_err(|_| io::Error::other("terminal lock failed"))?
                .clone();
            if let Some(registry) = registry {
                registry.disable()?;
            }
            *self
                .state
                .lock()
                .map_err(|_| io::Error::other("terminal lock failed"))? = None;
            self.config = None;
        }
        Ok(())
    }
}
