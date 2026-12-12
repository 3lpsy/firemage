use anyhow::Context;
use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};
use firemage_wire::{ShellSessionDefinition, WebTerminal};

/// Named shell sessions (servers only); create or attach one with `vm shell VM NAME`.
#[derive(clap::Subcommand)]
pub enum Command {
    /// List the named sessions of a running VM as JSON: running, configured and added ones.
    List { id: String },
    /// Add a session to the VM, copied from `--from` or the default shell, with overrides. It
    /// starts on the first `vm shell VM NAME` and stays until `vm session delete`.
    Add(AddArgs),
    /// Kill an added session if it runs and remove it; configured ones stay in the VM config.
    Delete { id: String, name: String },
    /// Hang up a named session; whatever is left of it gets SIGKILL 5 s later.
    Kill { id: String, name: String },
}

#[derive(clap::Args)]
pub struct AddArgs {
    /// VM name or id.
    pub id: String,
    /// New session name, unique on the VM: 1-32 of a-z, 0-9, '.', '_' or '-'.
    pub name: String,
    /// Configured or added session to copy; omitted copies the default shell.
    #[arg(long)]
    pub from: Option<String>,
    /// Replace the copied command with a JSON array of arguments.
    #[arg(long)]
    pub command: Option<String>,
    /// Append one argument to the command; repeat for more.
    #[arg(long = "arg", allow_hyphen_values = true)]
    pub args: Vec<String>,
    /// Absolute guest working directory; "" clears the copied one.
    #[arg(long)]
    pub cwd: Option<String>,
    /// Guest account name or uid; "" uses the terminal's default user.
    #[arg(long)]
    pub user: Option<String>,
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    let client = backend.remote_only("vm session")?;
    match command {
        // JSON escapes any control characters in guest-provided fields.
        Command::List { id } => {
            let vm = resolve::vm(backend, &id).await?;
            let live = client.shell_sessions(&vm).await?;
            let added = client.added_shell_sessions(&vm).await?;
            let terminal = backend.vm(&vm).await?.spec.web_terminal;
            print(&firemage_wire::session_listing(
                terminal.as_ref(),
                &added,
                &live,
            ))
        }
        Command::Add(args) => {
            let vm = resolve::vm(backend, &args.id).await?;
            let terminal = backend.vm(&vm).await?.spec.web_terminal;
            let terminal = terminal.context("this VM has no web terminal; enable shell access")?;
            let added = client.added_shell_sessions(&vm).await?;
            let session = client
                .add_shell_session(&vm, &definition(&args, &terminal, &added)?)
                .await?;
            eprintln!(
                "Added session {0}; attach with `firemage vm shell {1} {0}`",
                session.name, args.id
            );
            print(&session)
        }
        Command::Delete { id, name } => {
            let vm = resolve::vm(backend, &id).await?;
            client.delete_shell_session(&vm, &name).await?;
            eprintln!("Deleted session {name}");
            Ok(())
        }
        Command::Kill { id, name } => {
            let vm = resolve::vm(backend, &id).await?;
            client.kill_shell_session(&vm, &name).await?;
            eprintln!("Killed session {name}");
            Ok(())
        }
    }
}

/// The template from `--from` (or the default shell) with the flags applied, validated.
pub(crate) fn definition(
    args: &AddArgs,
    terminal: &WebTerminal,
    added: &[ShellSessionDefinition],
) -> anyhow::Result<ShellSessionDefinition> {
    let mut session = terminal.template(&args.name, args.from.as_deref(), added)?;
    if let Some(command) = &args.command {
        session.command =
            serde_json::from_str(command).context("--command must be a JSON array of strings")?;
    }
    session.command.extend(args.args.iter().cloned());
    if let Some(cwd) = &args.cwd {
        session.cwd = Some(cwd.clone()).filter(|cwd| !cwd.is_empty());
    }
    if let Some(user) = &args.user {
        session.user = Some(user.clone()).filter(|user| !user.is_empty());
    }
    session.validate()?;
    Ok(session)
}

#[cfg(test)]
mod tests;
