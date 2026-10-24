use crate::{
    App,
    error::{Error, Result},
};
use axum::{Json, extract::State, http::StatusCode};

// Charges the global login budget only; the OIDC routes have no username to key on.
pub(crate) async fn budget(app: &App) -> Result<()> {
    app.login_budget.lock().await.charge_global()
}
pub async fn login(
    State(app): State<App>,
    Json(input): Json<firemage_wire::Login>,
) -> Result<Json<firemage_wire::Token>> {
    let user = password_user(&app, input).await?;
    Ok(Json(session(&app, &user.id).await?))
}
pub(crate) async fn password_user(
    app: &App,
    input: firemage_wire::Login,
) -> Result<firemage_orm::users::Model> {
    firemage_wire::ensure_name(&input.username)?;
    app.login_budget
        .lock()
        .await
        .charge_password(&input.username)?;
    let user = firemage_queries::user_by_name(&app.runtime.db, &input.username).await?;
    let hash = user
        .as_ref()
        .and_then(|u| u.password_hash.clone())
        .unwrap_or_else(|| (*app.dummy_hash).clone());
    let valid = super::password_work(app, move || {
        Ok(firemage_auth::is_password_valid(&input.password, &hash))
    })
    .await?;
    let matched = user.as_ref().map(|user| user.id.clone());
    let user = user
        .filter(|u| valid && u.password_hash.is_some() && !u.disabled)
        .ok_or_else(|| {
            // Only an existing account's id; the submitted name and password never print.
            tracing::info!(
                method = "password",
                user = matched.as_deref(),
                "login failed"
            );
            Error(
                StatusCode::UNAUTHORIZED,
                "invalid username or password".into(),
            )
        })?;
    Ok(user)
}
pub(crate) async fn session(app: &App, user_id: &str) -> anyhow::Result<firemage_wire::Token> {
    let token = firemage_auth::new_token("session");
    let expires_at = firemage_queries::now() + app.management.snapshot().session_ttl()?;
    firemage_queries::insert_credential(
        &app.runtime.db,
        user_id,
        firemage_auth::token_hash(&token),
        "session",
        "login",
        expires_at,
    )
    .await?;
    tracing::info!(user = user_id, "login succeeded");
    Ok(firemage_wire::Token { token, expires_at })
}
