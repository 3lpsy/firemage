use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{CreateUser, UpdateUser, User};

pub fn view(user: firemage_orm::users::Model) -> User {
    User {
        id: user.id,
        username: user.username,
        admin: user.admin,
        disabled: user.disabled,
        oidc_subject: user.oidc_subject,
        oidc_issuer: user.oidc_issuer,
    }
}
fn issuer(app: &App, subject: &str) -> anyhow::Result<String> {
    firemage_errors::ensure_valid!(
        !subject.is_empty() && subject.len() <= 255 && !subject.chars().any(char::is_control),
        "invalid OIDC subject"
    );
    app.runtime
        .config
        .oidc_issuer
        .clone()
        .ok_or_else(|| firemage_errors::conflict!("configure OIDC issuer before linking users"))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<CreateUser>,
) -> Result<Json<User>> {
    identity.ensure_admin()?;
    firemage_wire::ensure_name(&input.username)?;
    crate::ensure!(
        input.password.is_some() || input.oidc_subject.is_some(),
        "password or OIDC subject required"
    );
    let issuer = input
        .oidc_subject
        .as_deref()
        .map(|subject| issuer(&app, subject))
        .transpose()?;
    let hash = match input.password {
        Some(password) => Some(
            crate::login::password_work(&app, move || firemage_auth::hash_password(&password))
                .await?,
        ),
        None => None,
    };
    let user = firemage_queries::add_user_with_issuer(
        &app.runtime.db,
        input.username,
        hash,
        input.admin,
        input.oidc_subject,
        issuer,
    )
    .await?;
    app.record(&identity, "user.create", &user.id).await?;
    Ok(Json(view(user)))
}
pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<Vec<User>>> {
    identity.ensure_admin()?;
    Ok(Json(
        firemage_queries::users(&app.runtime.db)
            .await?
            .into_iter()
            .map(view)
            .collect(),
    ))
}
pub async fn update(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<UpdateUser>,
) -> Result<Json<User>> {
    identity.ensure_admin()?;
    firemage_wire::ensure_name(&input.username)?;
    crate::ensure!(
        !input.clear_password || input.password.is_none(),
        "choose a new password or clear it"
    );
    let password_hash = match input.password {
        Some(password) => Some(
            crate::login::password_work(&app, move || firemage_auth::hash_password(&password))
                .await?,
        ),
        None => None,
    };
    // A started mutation finishes its credential drain even if the client disconnects.
    let user = firemage_runtime_host::spawn_operation(async move {
        let _guard = app.runtime.lock("users").await;
        let mut user = firemage_queries::user(&app.runtime.db, &id).await?;
        user.username = input.username;
        user.admin = input.admin;
        user.disabled = input.disabled;
        if let Some(hash) = password_hash {
            user.password_hash = Some(hash);
        }
        if input.clear_password {
            user.password_hash = None;
        }
        crate::ensure!(
            !input.clear_oidc || input.oidc_subject.is_none(),
            "choose an OIDC subject or clear the binding"
        );
        if input.clear_oidc {
            user.oidc_subject = None;
            user.oidc_issuer = None;
        }
        // Resending the stored subject keeps its binding, so an edit such as Disable never
        // depends on OIDC still being configured; with an issuer it relinks as before.
        if let Some(subject) = input.oidc_subject
            && (user.oidc_subject.as_ref() != Some(&subject)
                || app.runtime.config.oidc_issuer.is_some())
        {
            user.oidc_issuer = Some(issuer(&app, &subject)?);
            user.oidc_subject = Some(subject);
        }
        crate::ensure!(
            user.password_hash.is_some() || user.oidc_subject.is_some(),
            "user needs a password or OIDC binding"
        );
        let _credentials = app.runtime.lock("managed-identities").await;
        let user = firemage_queries::update_user(&app.runtime.db, user).await?;
        if user.disabled {
            app.runtime.fence_owner_credentials(&id).await?;
        }
        app.record(&identity, "user.update", &id).await?;
        Ok::<_, anyhow::Error>(user)
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(view(user)))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let _guard = app.runtime.lock("users").await;
    firemage_runtime_host::spawn_operation(async move {
        let _users = _guard;
        let _credentials = app.runtime.lock("managed-identities").await;
        firemage_queries::remove_user(&app.runtime.db, &id).await?;
        app.runtime.fence_owner_credentials(&id).await?;
        app.record(&identity, "user.delete", &id).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(StatusCode::NO_CONTENT)
}
