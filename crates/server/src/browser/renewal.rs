use crate::App;

/// Slides the browser session behind a mutation, the activity a person causes; the page's
/// background polls are reads and never renew. A failed write leaves the current expiry.
pub(crate) async fn renew(app: &App, credential: &mut firemage_orm::credentials::Model) {
    let renewed = match app.management.snapshot().session_ttl() {
        Ok(idle) => firemage_queries::renew_session(&app.runtime.db, credential, idle).await,
        Err(error) => Err(error),
    };
    match renewed {
        Ok(Some(expires_at)) => credential.expires_at = expires_at,
        Ok(None) => {}
        Err(error) => tracing::warn!(error = %format_args!("{error:#}"), "session renewal failed"),
    }
}
