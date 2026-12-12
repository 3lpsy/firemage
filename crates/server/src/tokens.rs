use crate::{
    App,
    error::{Error, Result},
    identity::Identity,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{ApiToken, ApiTokenScope, CreateApiToken, CreatedApiToken, Token};

const MAX_API_TOKENS: u64 = 256;
// Refresh and logout act on the session credential itself, so they stay session-only.
pub async fn refresh(identity: Identity, State(app): State<App>) -> Result<Json<Token>> {
    identity.ensure_session()?;
    let token = firemage_auth::new_token("session");
    let idle_end = firemage_queries::now() + app.management.snapshot().session_ttl()?;
    // A browser session's deadline also bounds a rotation, so a copied cookie cannot outlive it.
    let expires_at = identity
        .credential
        .renewable_until
        .map_or(idle_end, |deadline| idle_end.min(deadline));
    firemage_queries::rotate(
        &app.runtime.db,
        &identity.credential.token_hash,
        firemage_auth::token_hash(&token),
        expires_at,
    )
    .await?;
    app.record(&identity, "session.refresh", &identity.credential.id)
        .await?;
    Ok(Json(Token { token, expires_at }))
}
pub async fn logout(identity: Identity, State(app): State<App>) -> Result<StatusCode> {
    identity.ensure_session()?;
    firemage_queries::delete_token(&app.runtime.db, &identity.user.id, &identity.credential.id)
        .await?;
    app.record(&identity, "token.delete", &identity.credential.id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn list(identity: Identity, State(app): State<App>) -> Result<Json<Vec<ApiToken>>> {
    Ok(Json(
        firemage_queries::api_tokens(&app.runtime.db, &identity.user.id)
            .await?
            .into_iter()
            .map(|t| {
                Ok(ApiToken {
                    scope: ApiTokenScope::parse(&t.scope)?,
                    current: t.id == identity.credential.id,
                    id: t.id,
                    name: t.name,
                    expires_at: t.expires_at,
                })
            })
            .collect::<anyhow::Result<_>>()?,
    ))
}
pub async fn create(
    identity: Identity,
    State(app): State<App>,
    Json(input): Json<CreateApiToken>,
) -> Result<Json<CreatedApiToken>> {
    firemage_wire::ensure_name(&input.name)?;
    // A scoped token never mints a wider one.
    firemage_errors::ensure_permitted!(
        input
            .scope
            .is_within(ApiTokenScope::parse(&identity.credential.scope)?),
        "a token cannot mint a token with a wider scope than its own"
    );
    crate::ensure!(
        input.expires_at > firemage_queries::now(),
        "expiration must be a future Unix timestamp"
    );
    // A token is its user, but not past its own life: descendants expire with it.
    crate::ensure!(
        identity.credential.kind != "api" || input.expires_at <= identity.credential.expires_at,
        "an API token cannot mint a token that outlives it"
    );
    let maximum = app.management.snapshot().api_token_max_ttl()?;
    crate::ensure!(
        input.expires_at <= firemage_queries::now().saturating_add(maximum),
        "API tokens may live at most {maximum} seconds"
    );
    let token = firemage_auth::new_token("api");
    let credential = firemage_queries::insert_api_credential(
        &app.runtime.db,
        &identity.credential,
        firemage_auth::token_hash(&token),
        firemage_queries::ApiCredential {
            name: &input.name,
            expires_at: input.expires_at,
            scope: input.scope.as_str(),
        },
        MAX_API_TOKENS,
    )
    .await?;
    app.record(&identity, "token.create", &input.name).await?;
    Ok(Json(CreatedApiToken {
        id: credential.id,
        token,
        expires_at: input.expires_at,
        scope: input.scope,
    }))
}
/// `POST /v1/apitokens/rotate`: the calling API token replaces itself with a new one of the same
/// name, scope and lifetime, and stops working, so automation can renew the token it runs with.
pub async fn rotate(identity: Identity, State(app): State<App>) -> Result<Json<CreatedApiToken>> {
    let maximum = app.management.snapshot().api_token_max_ttl()?;
    let token = firemage_auth::new_token("api");
    let credential = firemage_queries::rotate_api_credential(
        &app.runtime.db,
        &identity.credential,
        firemage_auth::token_hash(&token),
        maximum,
    )
    .await?;
    // The old token is gone, so a failed activity write must not withhold the new one.
    if let Err(error) = app.record(&identity, "token.rotate", &credential.id).await {
        tracing::warn!(error = %format_args!("{error:#}"), "token rotation not recorded");
    }
    Ok(Json(CreatedApiToken {
        scope: ApiTokenScope::parse(&credential.scope)?,
        id: credential.id,
        token,
        expires_at: credential.expires_at,
    }))
}
pub async fn delete(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    // A scoped token revokes only tokens of its own scope, never sessions or wider tokens.
    if ApiTokenScope::parse(&identity.credential.scope)? != ApiTokenScope::Full {
        let scope = identity.credential.scope.as_str();
        let tokens = firemage_queries::api_tokens(&app.runtime.db, &identity.user.id).await?;
        if !tokens.iter().any(|t| t.id == id && t.scope == scope) {
            return Err(Error(StatusCode::NOT_FOUND, "token not found".into()));
        }
    }
    if !firemage_queries::delete_token(&app.runtime.db, &identity.user.id, &id).await? {
        return Err(Error(StatusCode::NOT_FOUND, "token not found".into()));
    }
    app.record(&identity, "token.delete", &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
