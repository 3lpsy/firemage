use crate::args::User;
use firemage_client::Client;
use firemage_wire::{CreateUser, UpdateUser};
use serde_json::Value;

/// Creates the first administrator directly in the database, before any server runs.
pub async fn bootstrap(username: String, config: firemage_config::Server) -> anyhow::Result<()> {
    firemage_wire::ensure_name(&username)?;
    tokio::fs::create_dir_all(config.data_dir()).await?;
    let db = firemage_queries::connect(&config.database()).await?;
    anyhow::ensure!(
        firemage_queries::users(&db).await?.is_empty(),
        "bootstrap only works on an empty user database"
    );
    let password = rpassword::prompt_password("New password: ")?;
    let confirm = rpassword::prompt_password("Confirm password: ")?;
    anyhow::ensure!(password == confirm, "passwords do not match");
    let hash = firemage_auth::hash_password(&password)?;
    firemage_queries::bootstrap(&db, username, hash).await?;
    eprintln!("Administrator created");
    Ok(())
}

pub async fn run(command: User, client: &Client) -> anyhow::Result<Value> {
    Ok(match command {
        User::List => client.get("/v1/users").await?,
        User::Get { id } => {
            firemage_wire::ensure_asset_id(&id)?;
            let users: Vec<firemage_wire::User> = client.get("/v1/users").await?;
            serde_json::to_value(
                users
                    .into_iter()
                    .find(|user| user.id == id)
                    .ok_or_else(|| anyhow::anyhow!("user not found"))?,
            )?
        }
        User::Create {
            username,
            admin,
            oidc_subject,
        } => {
            let password = if oidc_subject.is_none() {
                Some(rpassword::prompt_password("New user's password: ")?)
            } else {
                None
            };
            client
                .post(
                    "/v1/users",
                    &CreateUser {
                        username,
                        password,
                        admin,
                        oidc_subject,
                    },
                )
                .await?
        }
        User::Update {
            id,
            username,
            admin,
            disabled,
            password,
            clear_password,
            oidc_subject,
            clear_oidc,
        } => {
            firemage_wire::ensure_asset_id(&id)?;
            let password = if password {
                Some(rpassword::prompt_password("New password: ")?)
            } else {
                None
            };
            client
                .request(
                    "PUT",
                    &format!("/v1/users/{id}"),
                    Some(&UpdateUser {
                        username,
                        admin,
                        disabled,
                        password,
                        clear_password,
                        oidc_subject,
                        clear_oidc,
                    }),
                )
                .await?
        }
        User::Delete { id } => {
            firemage_wire::ensure_asset_id(&id)?;
            client.delete(&format!("/v1/users/{id}")).await?
        }
        User::Bootstrap { .. } => unreachable!("handled before connecting"),
    })
}
