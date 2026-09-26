use crate::backend::Backend;
use std::io::{IsTerminal, Read};

#[derive(clap::Subcommand)]
pub enum Command {
    List,
    /// Create or replace a secret. Prompts without echo unless --stdin or --env is used.
    Set {
        name: String,
        #[arg(long, conflicts_with = "env")]
        stdin: bool,
        /// Read the value from this environment variable.
        #[arg(long)]
        env: Option<String>,
    },
    Delete {
        name: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => crate::print(&backend.secrets().await?),
        Command::Set { name, stdin, env } => {
            firemage_wire::ensure_name(&name)?;
            let value = if let Some(variable) = env {
                firemage_manifest::ensure_env_name(&variable)?;
                std::env::var(&variable)
                    .map_err(|_| anyhow::anyhow!("environment variable {variable} is not set"))?
            } else if stdin {
                let mut value = String::new();
                std::io::stdin().take(65537).read_to_string(&mut value)?;
                value
            } else {
                anyhow::ensure!(
                    std::io::stdin().is_terminal(),
                    "secret set requires a terminal, --stdin or --env"
                );
                rpassword::prompt_password("Secret value: ")?
            };
            anyhow::ensure!(
                !value.is_empty() && value.len() <= 65536 && !value.contains('\0'),
                "secret must contain 1-65536 bytes without NUL"
            );
            crate::print(&backend.put_secret(&name, value).await?)
        }
        Command::Delete { name } => {
            firemage_wire::ensure_name(&name)?;
            backend.delete_secret(&name).await
        }
    }
}
