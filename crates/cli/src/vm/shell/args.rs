use super::detach::{DEFAULT_KEYS, DetachKeys, InterruptMode};

/// Arguments of `vm shell VM [NAME | --session NAME] [--detach-keys KEYS] [--user USER]
/// [-- CMD ARGS...]`. `named` lets `--detach-keys` require either session form.
#[derive(clap::Args)]
#[command(group = clap::ArgGroup::new("named").args(["name", "session"]))]
pub struct ShellArgs {
    /// VM name or id.
    pub id: String,
    /// Named session to create or attach; shorthand for `--session NAME`.
    #[arg(value_name = "NAME", conflicts_with = "session")]
    pub name: Option<String>,
    /// Guest account name (lowercase) or uid; needs a guest helper from this release.
    #[arg(long)]
    pub user: Option<String>,
    /// Create or attach the named session, which outlives this connection; `--user` and the
    /// command apply only when it is created, and a session the VM configures takes neither.
    #[arg(long)]
    pub session: Option<String>,
    /// Detach sequence for a named session, `ctrl-p,ctrl-q` by default (docker syntax); ""
    /// turns it off.
    #[arg(long, requires = "named")]
    pub detach_keys: Option<String>,
    /// Typed Ctrl+C: detach named sessions by default; ephemeral shells always forward it.
    #[arg(long, value_enum)]
    pub interrupt: Option<InterruptMode>,
    /// Command to run instead of `web_terminal.command`; relative programs search the guest PATH.
    #[arg(last = true)]
    pub command: Vec<String>,
}

impl ShellArgs {
    pub fn request(&self, (rows, cols): (u16, u16)) -> firemage_wire::ShellAttachRequest {
        firemage_wire::ShellAttachRequest {
            command: (!self.command.is_empty()).then(|| self.command.clone()),
            user: self.user.clone(),
            session: self.session().map(str::to_owned),
            rows: Some(rows),
            cols: Some(cols),
            main: false,
        }
    }

    pub fn plan(&self) -> anyhow::Result<super::run::Plan> {
        let interrupt = self.interrupt_mode()?;
        let detach = self.detach_keys()?;
        if let Some(keys) = &detach {
            keys.ensure_compatible(interrupt)?;
        }
        let mut request = self.request((24, 80));
        (request.rows, request.cols) = (None, None);
        Ok(super::run::Plan {
            vm: self.id.clone(),
            request,
            detach,
            interrupt,
            is_override: self.is_override(),
        })
    }

    /// The positional NAME or `--session`.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref().or(self.name.as_deref())
    }

    fn interrupt_mode(&self) -> anyhow::Result<InterruptMode> {
        if self.session().is_none() {
            anyhow::ensure!(
                self.interrupt != Some(InterruptMode::Detach),
                "ephemeral shells forward Ctrl+C; use a named session for --interrupt detach"
            );
            return Ok(InterruptMode::Forward);
        }
        Ok(self.interrupt.unwrap_or(InterruptMode::Detach))
    }

    /// Detach keys apply only to named sessions; for an ephemeral shell detaching is exiting.
    pub fn detach_keys(&self) -> anyhow::Result<Option<DetachKeys>> {
        if self.session().is_none() {
            return Ok(None);
        }
        DetachKeys::parse(self.detach_keys.as_deref().unwrap_or(DEFAULT_KEYS))
    }

    /// Whether `--user` or a command was given, which an existing session ignores.
    pub fn is_override(&self) -> bool {
        self.user.is_some() || !self.command.is_empty()
    }
}
