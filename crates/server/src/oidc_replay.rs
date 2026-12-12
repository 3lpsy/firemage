pub(crate) async fn ensure_first_use(
    db: &firemage_queries::DatabaseConnection,
    token: &str,
    issued_at: u64,
) -> anyhow::Result<()> {
    // ECDSA permits alternate valid signatures for the same signed header and claims.
    let (signed, _) = token
        .rsplit_once('.')
        .ok_or_else(|| firemage_errors::invalid!("invalid OIDC identity token"))?;
    // Freshness accepts the entire iat+300 second, including tokens issued ahead of our clock.
    let expires_at = i64::try_from(issued_at)?
        .checked_add(301)
        .ok_or_else(|| firemage_errors::invalid!("invalid OIDC issue time"))?;
    firemage_queries::consume_oidc_token(db, &firemage_auth::token_hash(signed), expires_at).await
}
