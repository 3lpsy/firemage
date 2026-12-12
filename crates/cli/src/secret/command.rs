use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, upload};
use std::io::{IsTerminal, Read};

#[derive(clap::Subcommand)]
pub enum Command {
    List,
    /// Create or replace a secret. Prompts without echo unless --stdin or --env is used.
    Set {
        name: String,
        /// Read the value from stdin; one trailing line ending is dropped.
        #[arg(long, conflicts_with = "env")]
        stdin: bool,
        /// Keep stdin bytes verbatim, including a trailing line ending.
        #[arg(long, requires = "stdin")]
        no_newline_trim: bool,
        /// Read the value from this environment variable.
        #[arg(long)]
        env: Option<String>,
    },
    /// Create or replace a Vault-backed source from a JSON file containing references only.
    Source {
        name: String,
        file: std::path::PathBuf,
        /// Required when replacing an existing Secret source.
        #[arg(long)]
        revision: Option<u64>,
    },
    Check {
        name: String,
    },
    Refresh {
        name: String,
    },
    Delete {
        name: String,
    },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List => print(&backend.secrets().await?),
        Command::Set {
            name,
            stdin,
            no_newline_trim,
            env,
        } => {
            firemage_wire::ensure_name(&name)?;
            let value = if let Some(variable) = env {
                firemage_manifest::ensure_env_name(&variable)?;
                std::env::var(&variable)
                    .map_err(|_| anyhow::anyhow!("environment variable {variable} is not set"))?
            } else if stdin {
                let mut value = String::new();
                std::io::stdin()
                    .take(firemage_wire::SECRET_VALUE_MAX_BYTES as u64 + 1)
                    .read_to_string(&mut value)?;
                if no_newline_trim {
                    value
                } else {
                    strip_trailing_newline(value)
                }
            } else {
                anyhow::ensure!(
                    std::io::stdin().is_terminal(),
                    "secret set requires a terminal, --stdin or --env"
                );
                rpassword::prompt_password("Secret value: ")?
            };
            firemage_wire::ensure_secret_value(&value)?;
            print(&backend.put_secret(&name, value).await?)
        }
        Command::Source {
            name,
            file,
            revision,
        } => {
            firemage_wire::ensure_name(&name)?;
            let bytes = upload::read(&file, 64 * 1024, false)?;
            let mut source: firemage_wire::VaultKvSource = serde_json::from_slice(&bytes)?;
            source.provider =
                crate::credential_provider::resolve(backend, &source.provider).await?;
            let input = firemage_wire::SecretSourceUpdate { revision, source };
            print(&backend.put_secret_source(&name, &input).await?)
        }
        Command::Check { name } => {
            firemage_wire::ensure_name(&name)?;
            print(&backend.check_secret(&name).await?)
        }
        Command::Refresh { name } => {
            firemage_wire::ensure_name(&name)?;
            backend.refresh_secret(&name).await
        }
        Command::Delete { name } => {
            firemage_wire::ensure_name(&name)?;
            backend.delete_secret(&name).await
        }
    }
}

/// Drops exactly one trailing `\n` or `\r\n`, the line ending editors and `echo` append.
pub(super) fn strip_trailing_newline(mut value: String) -> String {
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    value
}
