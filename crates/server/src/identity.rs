use crate::{
    App,
    error::{Error, Result},
};
use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{StatusCode, request::Parts},
};

pub struct Identity {
    pub user: firemage_orm::users::Model,
    pub credential: firemage_orm::credentials::Model,
    bearer: bool,
}

// Reject privileged mutations before body extractors buffer uploads or parse JSON.
pub struct AdminIdentity(pub Identity);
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
            crate::browser::cookie(&parts.headers, crate::browser::SESSION_COOKIE)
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
        let (user, credential) = firemage_auth::authenticate(&app.runtime.db, token)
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
        crate::request_log::record_user(parts, &user.id);
        Ok(Self {
            user,
            credential,
            bearer: !browser,
        })
    }
}
impl Identity {
    /// True when the request authenticated with an `Authorization: Bearer` header.
    pub fn is_bearer(&self) -> bool {
        self.bearer
    }
    /// Owner filter for list/get calls: `None` lets an administrator see every owner.
    pub fn owner_scope(&self) -> Option<&str> {
        (!self.user.admin).then_some(self.user.id.as_str())
    }
    pub fn ensure_admin(&self) -> Result<()> {
        if !self.user.admin {
            return Err(Error(
                StatusCode::FORBIDDEN,
                "administrator required for host resource access".into(),
            ));
        }
        Ok(())
    }
    /// Only browser logout is session-bound; an API token is its administrator everywhere else.
    pub fn ensure_session(&self) -> Result<()> {
        if self.credential.kind != "session" {
            return Err(Error(
                StatusCode::FORBIDDEN,
                "session login required".into(),
            ));
        }
        Ok(())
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
#[path = "tests/asset_authorization_tests.rs"]
mod tests;
