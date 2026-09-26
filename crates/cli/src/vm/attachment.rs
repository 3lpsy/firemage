use crate::backend::Backend;
use firemage_wire::{AssetAttachment, AttachmentView, Vm};

#[derive(clap::Subcommand)]
pub enum Command {
    /// Every file the guest receives: assets, secrets and inline boot files.
    List { id: String },
    /// Attach an asset at an absolute guest path (the VM must be stopped).
    Add {
        id: String,
        asset_id: String,
        destination: String,
        #[arg(long, default_value_t = 0)]
        uid: u32,
        #[arg(long, default_value_t = 0)]
        gid: u32,
        /// Octal permissions.
        #[arg(long, default_value = "644", value_parser = parse_mode)]
        mode: u32,
    },
    /// Detach the asset at a guest path.
    Remove { id: String, destination: String },
}

fn parse_mode(value: &str) -> Result<u32, String> {
    u32::from_str_radix(value, 8).map_err(|_| "mode must be octal".to_owned())
}

pub async fn run(command: Command, backend: &Backend) -> anyhow::Result<()> {
    match command {
        Command::List { id } => crate::print(
            &backend
                .attachments(&crate::resolve::vm(backend, &id).await?)
                .await?,
        ),
        Command::Add {
            id,
            asset_id,
            destination,
            uid,
            gid,
            mode,
        } => {
            let asset_id = crate::resolve::asset(backend, &asset_id).await?;
            let attachment = AssetAttachment {
                asset_id,
                destination,
                uid,
                gid,
                mode,
            };
            attachment.validate()?;
            let vm = backend
                .edit_attachments(&crate::resolve::vm(backend, &id).await?, |attachments| {
                    anyhow::ensure!(
                        !attachments
                            .iter()
                            .any(|a| a.destination == attachment.destination),
                        "destination {} is already attached",
                        attachment.destination
                    );
                    attachments.push(attachment.clone());
                    Ok(())
                })
                .await?;
            crate::print(&vm)
        }
        Command::Remove { id, destination } => {
            let vm = backend
                .edit_attachments(&crate::resolve::vm(backend, &id).await?, |attachments| {
                    let before = attachments.len();
                    attachments.retain(|a| a.destination != destination);
                    anyhow::ensure!(
                        attachments.len() < before,
                        "nothing is attached at {destination}"
                    );
                    Ok(())
                })
                .await?;
            crate::print(&vm)
        }
    }
}

impl Backend {
    pub async fn attachments(&self, id: &str) -> anyhow::Result<Vec<AttachmentView>> {
        match self {
            Self::Remote(client) => client.get(&format!("/v1/vms/{id}/attachments")).await,
            Self::Direct(direct) => direct.runtime().attachments(&direct.owner, id).await,
        }
    }
    /// Remote: read the spec, edit, PUT. Direct: the runtime does the same in one call.
    pub async fn edit_attachments(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Vec<AssetAttachment>) -> anyhow::Result<()>,
    ) -> anyhow::Result<Vm> {
        match self {
            Self::Remote(_) => {
                let mut vm = self.vm(id).await?;
                edit(&mut vm.spec.attachments)?;
                self.update(id, vm.spec).await
            }
            Self::Direct(direct) => {
                let vm = direct
                    .runtime()
                    .edit_attachments(&direct.owner, id, edit)
                    .await?;
                direct.record("vm.update", id).await?;
                Ok(vm)
            }
        }
    }
}
