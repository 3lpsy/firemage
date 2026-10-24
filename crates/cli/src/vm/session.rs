use crate::backend::Backend;

/// Named shell sessions (servers only); create or attach one with `vm shell VM NAME`.
#[derive(clap::Subcommand)]
pub enum Command {
    /// List the named sessions of a running VM as JSON, configured ones not started included.
    List { id: String },
    /// Hang up a named session; whatever is left of it gets SIGKILL 5 s later.
    Kill { id: String, name: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    let client = backend.remote_only("vm session")?;
    match command {
        // JSON escapes any control characters in guest-provided fields.
        Command::List { id } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            let live = client.shell_sessions(&vm).await?;
            let terminal = backend.vm(&vm).await?.spec.web_terminal;
            crate::print(&firemage_wire::session_listing(terminal.as_ref(), &live))
        }
        Command::Kill { id, name } => {
            let vm = crate::resolve::vm(backend, &id).await?;
            client.kill_shell_session(&vm, &name).await?;
            eprintln!("Killed session {name}");
            Ok(())
        }
    }
}
