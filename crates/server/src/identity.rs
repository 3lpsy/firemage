use crate::{
    App,
    error::{Error, Result},
};
use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{StatusCode, request::Parts},
};

pub use firemage_server_extractors::{AdminIdentity, Identity};

// Reject privileged mutations before body extractors buffer uploads or parse JSON.
impl FromRequestParts<App> for AdminIdentity {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let identity = Identity::from_request_parts(parts, app).await?;
        identity.ensure_admin()?;
        Ok(Self(identity))
    }
}
impl FromRequestParts<App> for Identity {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let bearer = parts.headers.get("authorization");
        let browser = bearer.is_none();
        let token = if let Some(value) = bearer {
            value
                .to_str()
                .ok()
                .and_then(|value| value.strip_prefix("Bearer "))
        } else {
            crate::browser::cookie(&parts.headers, crate::browser::Cookie::Session.name(app))
        }
        .ok_or_else(|| {
            tracing::debug!(reason = "missing", "authentication failed");
            Error(StatusCode::UNAUTHORIZED, "login required".into())
        })?;
        if browser {
            if parts.uri.path().starts_with("/v1/auth/") {
                return Err(Error(
                    StatusCode::UNAUTHORIZED,
                    "bearer token required".into(),
                ));
            }
            if !matches!(
                parts.method,
                axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
            ) {
                crate::browser::ensure_csrf(app, &parts.headers, token)?;
            }
        }
        let (user, mut credential) = firemage_auth::authenticate(&app.runtime.reads, token)
            .await
            .map_err(|_| {
                tracing::debug!(reason = "invalid", "authentication failed");
                Error(StatusCode::UNAUTHORIZED, "invalid or expired token".into())
            })?;
        if browser && credential.kind != "session" {
            return Err(Error(
                StatusCode::UNAUTHORIZED,
                "browser session required".into(),
            ));
        }
        // Only a mutation that passed the CSRF check above counts as the user's activity.
        if browser && !parts.method.is_safe() {
            crate::browser::renew(app, &mut credential).await;
        }
        crate::request_log::record_user(parts, &user.id);
        let scope = firemage_wire::ApiTokenScope::parse(&credential.scope)?;
        let route = parts
            .extensions
            .get::<axum::extract::MatchedPath>()
            .map(axum::extract::MatchedPath::as_str);
        crate::token_scope::ensure_allowed(scope, &parts.method, route)?;
        Ok(Identity::authenticated(user, credential, !browser))
    }
}
// Handlers that need only the runtime take `State<Runtime>`, so they can live outside this crate.
impl axum::extract::FromRef<App> for firemage_runtime::Runtime {
    fn from_ref(app: &App) -> Self {
        app.runtime.clone()
    }
}
pub async fn me(identity: Identity, State(_): State<App>) -> Json<firemage_wire::User> {
    Json(firemage_wire::User {
        id: identity.user.id,
        username: identity.user.username,
        admin: identity.user.admin,
        disabled: identity.user.disabled,
        oidc_subject: identity.user.oidc_subject,
        oidc_issuer: identity.user.oidc_issuer,
    })
}

#[cfg(test)]
mod tests;
