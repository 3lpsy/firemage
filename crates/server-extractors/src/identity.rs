use crate::error::{Error, Result};
use axum::http::StatusCode;

/// An authenticated caller. Only the server's request extractor builds one, after it checked
/// the bearer token or the browser session and its CSRF token.
pub struct Identity {
    pub user: firemage_orm::users::Model,
    pub credential: firemage_orm::credentials::Model,
    bearer: bool,
}

/// An administrator's `Identity`, checked before any body extractor runs.
pub struct AdminIdentity(pub Identity);

impl Identity {
    pub fn authenticated(
        user: firemage_orm::users::Model,
        credential: firemage_orm::credentials::Model,
        bearer: bool,
    ) -> Self {
        Self {
            user,
            credential,
            bearer,
        }
    }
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
    /// Writes one activity-log row for a change this caller made.
    pub async fn record(
        &self,
        runtime: &firemage_runtime::Runtime,
        action: &str,
        resource: &str,
    ) -> anyhow::Result<()> {
        // The request line carries the change at info; the resource may be a user-chosen name.
        tracing::debug!(user = %self.user.id, action, "activity recorded");
        firemage_queries::record_activity(
            &runtime.db,
            &self.user.id,
            &self.user.username,
            action,
            resource,
        )
        .await
    }
}
