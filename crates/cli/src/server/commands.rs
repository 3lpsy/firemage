use crate::args::{ApiToken, Command, ConfigCommand};
use firemage_cli_support::print;
use firemage_client::Client;
use serde_json::Value;

/// Verbs that only exist against a server: identity, tokens, users, managed config.
pub async fn run(command: Command, client: &Client) -> anyhow::Result<()> {
    let value: Value = match command {
        Command::Update(command) => super::update::run(command, client).await?,
        Command::Whoami => client.get("/v1/me").await?,
        Command::Logout => client.post("/v1/auth/logout", &Value::Null).await?,
        Command::Apitoken(command) => match command {
            ApiToken::List => client.get("/v1/apitokens").await?,
            ApiToken::Create {
                name,
                expires_at,
                scope,
                save: false,
            } => {
                client
                    .post(
                        "/v1/apitokens",
                        &firemage_wire::CreateApiToken {
                            name,
                            expires_at,
                            scope,
                        },
                    )
                    .await?
            }
            ApiToken::Create { save: true, .. } => unreachable!("saved by credentials"),
            ApiToken::Delete { id } => {
                firemage_wire::ensure_asset_id(&id)?;
                client.delete(&format!("/v1/apitokens/{id}")).await?
            }
        },
        Command::User(command) => super::users::run(command, client).await?,
        Command::Config(command) => match command {
            ConfigCommand::Show => client.get("/v1/config").await?,
            ConfigCommand::Validate { file, revision } => {
                client
                    .post("/v1/config/validate", &edit(&file, revision)?)
                    .await?
            }
            ConfigCommand::Update { file, revision } => {
                client
                    .request("PUT", "/v1/config", Some(&edit(&file, revision)?))
                    .await?
            }
        },
        _ => unreachable!("dispatched by main"),
    };
    // Body-less mutations (logout, deletes) succeed silently, like the resource verbs.
    if value.is_null() {
        return Ok(());
    }
    print(&value)
}

fn edit(file: &std::path::Path, revision: String) -> anyhow::Result<firemage_config::ConfigEdit> {
    let toml = std::fs::read_to_string(file)?;
    anyhow::ensure!(toml.len() <= 1024 * 1024, "configuration exceeds 1 MiB");
    Ok(firemage_config::ConfigEdit {
        toml,
        revision,
        keep_host_managed: false,
    })
}
