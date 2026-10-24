use firemage_guest_protocol::{MAX_TERMINAL_CONFIG_BYTES, MainConfig, TerminalConfig};
use std::{fs::File, io, io::Read, path::Path, time::Duration};

/// Where `setup.sh` seeds the limits from `web_terminal`.
pub const SEEDED_CONFIG: &str = "/firemage/input/firemage/terminal.json";

/// Registry limits; `Default` matches a helper started without `--terminal-config`.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Named (running or exited) and ephemeral sessions together.
    pub max_sessions: usize,
    /// Replay window per named session, in bytes.
    pub scrollback: usize,
    /// Kills a running session left detached this long.
    pub detached_timeout: Option<Duration>,
    /// Time between the hangup and the SIGKILL sweep.
    pub kill_grace: Duration,
    /// An attached client that takes no output for this long is detached.
    pub stall: Duration,
    pub mount_freezer: bool,
    /// Set with `workload.tty`: the helper accepts the main workload's PTY.
    pub main: Option<MainConfig>,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from_config(&TerminalConfig::default())
    }
}

impl Limits {
    pub fn from_config(config: &TerminalConfig) -> Self {
        Self {
            max_sessions: config.max_sessions as usize,
            scrollback: config.scrollback_kib as usize * 1024,
            detached_timeout: (config.detached_timeout_secs > 0)
                .then(|| Duration::from_secs(config.detached_timeout_secs)),
            kill_grace: Duration::from_secs(5),
            stall: Duration::from_secs(10),
            mount_freezer: config.mount_freezer,
            main: config.main,
        }
    }

    /// `--terminal-config`, else the seeded file when present, else the defaults. Reading the
    /// seed without a flag keeps `setup.sh` compatible with helpers that predate the flag.
    pub fn resolve(flag: Option<&Path>, seeded: &Path) -> io::Result<Self> {
        match flag {
            Some(path) => Self::load(path),
            None if seeded.exists() => Self::load(seeded),
            None => Ok(Self::default()),
        }
    }

    /// Reads and validates `terminal.json` (at most 4 KiB).
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut text = String::new();
        File::open(path)?
            .take(MAX_TERMINAL_CONFIG_BYTES + 1)
            .read_to_string(&mut text)?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> io::Result<Self> {
        if text.len() as u64 > MAX_TERMINAL_CONFIG_BYTES {
            return Err(io::Error::other("terminal configuration exceeds 4 KiB"));
        }
        let config: TerminalConfig = serde_json::from_str(text).map_err(|error| {
            io::Error::other(format!("invalid terminal configuration: {error}"))
        })?;
        config.validate()?;
        Ok(Self::from_config(&config))
    }
}
