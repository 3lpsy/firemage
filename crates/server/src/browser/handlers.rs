use super::cookies::{Cookie, cookie, csrf, ensure_origin, set_cookie};
use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub(super) fn view(
    app: &App,
    user: Option<&firemage_orm::users::Model>,
    token: Option<&str>,
) -> Value {
    json!({
        "user": user.map(|user| json!({"id":user.id,"username":user.username,"admin":user.admin})),
        "csrf_token": token.map(csrf),
        "password_enabled": true,
        "oidc_enabled": app.runtime.config.oidc_issuer.is_some() && app.runtime.config.oidc_client_id.is_some() && app.runtime.config.public_url.is_some(),
        // Only beside a user: an anonymous or bearer-token caller never receives a client token.
        "rum": user.and_then(|_| rum(&app.runtime.config.rum(), app.tracing_enabled))
    })
}

/// What the page's loader starts the SDK with, or none while RUM is off.
fn rum(rum: &firemage_config::Rum, tracing_enabled: bool) -> Option<Value> {
    rum.enabled.then(|| {
        json!({
            "site": rum.site,
            "organization": rum.organization,
            "client_token": rum.client_token,
            "service": rum.service,
            "env": rum.env,
            "version": env!("CARGO_PKG_VERSION"),
            "session_sample_rate": rum.session_sample_rate,
            "tracing_enabled": tracing_enabled,
            "source_revision": option_env!("FIREMAGE_SOURCE_REVISION").filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())),
        })
    })
}

pub(super) async fn session(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    if let Some(token) = cookie(&headers, Cookie::Session.name(&app))
        && let Ok((user, credential)) = firemage_auth::authenticate(&app.runtime.db, token).await
        && credential.kind == "session"
    {
        return Ok(Json(view(&app, Some(&user), Some(token))));
    }
    Ok(Json(view(&app, None, None)))
}

pub(super) async fn login(
    State(app): State<App>,
    headers: HeaderMap,
    peer: crate::login::Peer,
    Json(input): Json<firemage_wire::Login>,
) -> Result<Response> {
    ensure_origin(&app, &headers)?;
    let user = crate::login::password_user(&app, &peer, input).await?;
    // A successful login replaces the browser's previous session.
    if let Some(old) = cookie(&headers, Cookie::Session.name(&app))
        && let Ok((owner, credential)) = firemage_auth::authenticate(&app.runtime.db, old).await
        && credential.kind == "session"
    {
        firemage_queries::delete_token(&app.runtime.db, &owner.id, &credential.id).await?;
    }
    issued(&app, &user).await
}

/// A browser session slides with activity up to `session_max_lifetime`, so its cookie lasts that
/// long and the server ends it sooner once it sits idle.
pub(super) async fn issued(app: &App, user: &firemage_orm::users::Model) -> Result<Response> {
    let lifetime = app.management.snapshot().session_max_lifetime()?;
    let deadline = firemage_queries::now() + lifetime;
    let issued = crate::login::session(app, user, "browser", Some(deadline)).await?;
    let cookie = set_cookie(app, Cookie::Session, &issued.token, lifetime)?;
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(view(app, Some(user), Some(&issued.token))),
    )
        .into_response())
}

pub(super) async fn logout(identity: Identity, State(app): State<App>) -> Result<Response> {
    identity.ensure_session()?;
    app.record(&identity, "auth.logout", "browser").await?;
    firemage_queries::delete_token(&app.runtime.db, &identity.user.id, &identity.credential.id)
        .await?;
    Ok((
        [(
            header::SET_COOKIE,
            set_cookie(&app, Cookie::Session, "", 0)?,
        )],
        Json(view(&app, None, None)),
    )
        .into_response())
}
