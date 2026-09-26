use crate::backend::Backend;
use std::path::PathBuf;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Download the egress interception CA certificate (PEM); prints it without OUTPUT.
    Ca { output: Option<PathBuf> },
}

pub async fn run(command: Option<Command>, backend: &Backend) -> anyhow::Result<()> {
    match command {
        None => crate::print(&backend.host_summary().await?),
        Some(Command::Ca { output }) => {
            let pem = backend.egress_ca().await?;
            match output {
                Some(path) => crate::save_new(&path, pem.as_bytes()),
                None => {
                    print!("{pem}");
                    Ok(())
                }
            }
        }
    }
}

pub async fn activity(backend: &Backend) -> anyhow::Result<()> {
    crate::print(&backend.activity().await?)
}
