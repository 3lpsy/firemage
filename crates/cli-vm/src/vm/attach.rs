use super::shell::{DEFAULT_KEYS, DetachKeys, InterruptMode, Plan, run_plan};
use firemage_cli_support::backend::Backend;

/// Arguments of `vm attach VM [--detach-keys KEYS]`.
#[derive(clap::Args)]
pub struct AttachArgs {
    /// VM name or id.
    pub id: String,
    /// Detach sequence, `ctrl-p,ctrl-q` by default (docker syntax); "" turns it off.
    #[arg(long)]
    pub detach_keys: Option<String>,
    /// Typed Ctrl+C detaches by default; forward sends it to the main program.
    #[arg(long, value_enum, default_value = "detach")]
    pub interrupt: InterruptMode,
}

impl AttachArgs {
    pub fn plan(&self) -> anyhow::Result<Plan> {
        let detach = DetachKeys::parse(self.detach_keys.as_deref().unwrap_or(DEFAULT_KEYS))?;
        if let Some(keys) = &detach {
            keys.ensure_compatible(self.interrupt)?;
        }
        Ok(Plan {
            vm: self.id.clone(),
            request: firemage_wire::ShellAttachRequest {
                main: true,
                ..Default::default()
            },
            detach,
            interrupt: self.interrupt,
            is_override: false,
        })
    }
}

/// Attaches to the main workload (`workload.tty`) and exits with its status once it ends.
pub async fn run(backend: &Backend, args: AttachArgs) -> anyhow::Result<()> {
    run_plan(backend, "vm attach", args.plan()).await
}
