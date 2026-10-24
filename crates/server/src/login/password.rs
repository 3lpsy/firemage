use crate::{
    App,
    error::{Error, Result},
};
use axum::http::StatusCode;

// Four default Argon2 hashes need about 76 MiB; rate limits alone allow a 300-request burst.
pub(crate) async fn password_work<T: Send + 'static>(
    app: &App,
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T> {
    let permit = app
        .password_slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            Error(
                StatusCode::TOO_MANY_REQUESTS,
                "login rate limit reached; retry in a minute".into(),
            )
        })?;
    Ok(tokio::task::spawn_blocking(move || {
        // A cancelled HTTP request cannot cancel Argon2, so its task retains the permit.
        let _permit = permit;
        work()
    })
    .await
    .map_err(anyhow::Error::from)??)
}
