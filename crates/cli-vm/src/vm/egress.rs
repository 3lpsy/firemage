use firemage_cli_support::backend::Backend;
use firemage_cli_support::{print, resolve};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Bind a catalog policy by alias or id; a running VM switches routes in place.
    Assign {
        id: String,
        #[arg(required = true, num_args = 1..)]
        policies: Vec<String>,
    },
    /// Remove the policy binding.
    Clear { id: String },
    /// Inspect effective proxy and tunnel routes.
    Status { id: String },
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::Assign { id, policies } => {
            let mut policy_ids = Vec::new();
            for policy in policies {
                policy_ids.push(resolve::policy(backend, &policy).await?);
            }
            print(
                &backend
                    .assign_egress_policies(&resolve::vm(backend, &id).await?, policy_ids)
                    .await?,
            )
        }
        Command::Clear { id } => print(
            &backend
                .assign_egress_policies(&resolve::vm(backend, &id).await?, Vec::new())
                .await?,
        ),
        Command::Status { id } => print(
            &backend
                .egress_status(&resolve::vm(backend, &id).await?)
                .await?,
        ),
    }
}
