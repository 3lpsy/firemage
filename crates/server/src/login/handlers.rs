use super::Peer;
use crate::{
    App,
    error::{Error, Result},
};
use axum::{Json, extract::State, http::StatusCode};

// Charges the peer and global login budgets; the OIDC routes have no username to key on.
pub(crate) async fn budget(app: &App, peer: &Peer) -> Result<()> {
    app.login_budget.lock().await.charge_global(peer.0)
}
pub async fn login(
    State(app): State<App>,
    peer: Peer,
    Json(input): Json<firemage_wire::Login>,
) -> Result<Json<firemage_wire::Token>> {
    let user = password_user(&app, &peer, input).await?;
    Ok(Json(session(&app, &user, "api", None).await?))
}
pub(crate) async fn password_user(
    app: &App,
    peer: &Peer,
    input: firemage_wire::Login,
) -> Result<firemage_orm::users::Model> {
    firemage_wire::ensure_name(&input.username)?;
    app.login_budget
        .lock()
        .await
        .charge_password(peer.0, &input.username)?;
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
/// Issues a session for every login route; `via` (`browser` or `api`) is the recorded
/// resource, written before the credential so no session exists without its audit row. A
/// session with `renewable_until` slides with activity up to it and never expires after it.
pub(crate) async fn session(
    app: &App,
    user: &firemage_orm::users::Model,
    via: &str,
    renewable_until: Option<i64>,
) -> anyhow::Result<firemage_wire::Token> {
    let token = firemage_auth::new_token("session");
    let idle_end = firemage_queries::now() + app.management.snapshot().session_ttl()?;
    let expires_at = renewable_until.map_or(idle_end, |deadline| idle_end.min(deadline));
    // Logins are rare, so each one clears the credentials that expired since the last.
    firemage_queries::delete_expired_credentials(&app.runtime.db).await?;
    firemage_queries::record_activity(&app.runtime.db, &user.id, &user.username, "auth.login", via)
        .await?;
    firemage_queries::insert_session(
        &app.runtime.db,
        user,
        firemage_auth::token_hash(&token),
        expires_at,
        renewable_until,
    )
    .await?;
    tracing::info!(user = user.id.as_str(), "login succeeded");
    Ok(firemage_wire::Token { token, expires_at })
}
