use firemage_cli_support::backend::Backend;
use firemage_cli_support::print;
use firemage_wire::*;
use std::path::Path;

pub async fn resolve(backend: &Backend, name: &str) -> anyhow::Result<ServerTrust> {
    if ensure_identity_id(name).is_ok() {
        return backend.server_trust(name).await;
    }
    ensure_identity_alias(name)?;
    backend
        .server_trusts()
        .await?
        .into_iter()
        .find(|row| row.alias == name)
        .ok_or_else(|| anyhow::anyhow!("server trust not found"))
}

fn input(path: &Path, material: Option<&Path>) -> anyhow::Result<TrustInput> {
    let text = super::material::read(path)?;
    let mut input: TrustInput = firemage_redact::from_toml(std::str::from_utf8(&text)?)?;
    if let Some(material) = material {
        anyhow::ensure!(
            input.public_material_base64.is_none(),
            "provide public material in the file or --material, not both"
        );
        input.public_material_base64 = Some(super::material::encoded(material)?);
    }
    input.validate()?;
    Ok(input)
}

pub async fn run(command: super::args::TrustCommand, backend: &Backend) -> anyhow::Result<()> {
    use super::args::TrustCommand;
    match command {
        TrustCommand::List => print(&backend.server_trusts().await?),
        TrustCommand::Get { name } => print(&resolve(backend, &name).await?),
        TrustCommand::Create { file, material } => print(
            &backend
                .create_server_trust(input(&file, material.as_deref())?)
                .await?,
        ),
        TrustCommand::Update {
            name,
            file,
            material,
            expected_fingerprint,
        } => {
            let row = resolve(backend, &name).await?;
            print(
                &backend
                    .update_server_trust(
                        &row.id,
                        TrustUpdate {
                            generation: row.generation,
                            input: input(&file, material.as_deref())?,
                            expected_fingerprints: expected_fingerprint,
                        },
                    )
                    .await?,
            )
        }
        TrustCommand::Delete { name } => {
            backend
                .delete_server_trust(&resolve(backend, &name).await?.id)
                .await
        }
    }
}
