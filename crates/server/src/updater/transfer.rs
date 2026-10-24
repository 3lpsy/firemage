use anyhow::Context;
use firemage_outbound::RoutedClient;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub(super) async fn response(
    client: &RoutedClient,
    url: &str,
) -> anyhow::Result<reqwest::Response> {
    let mut url = firemage_update::ensure_https(url)?;
    for _ in 0..=5 {
        let mut request = reqwest::Request::new(reqwest::Method::GET, url.clone());
        request
            .headers_mut()
            .insert(reqwest::header::CACHE_CONTROL, "no-cache".parse()?);
        let response = client.execute(request).await?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .context("update redirect has no location")?
                .to_str()?;
            url = firemage_update::ensure_https(url.join(location)?.as_str())?;
            continue;
        }
        anyhow::ensure!(
            response.status().is_success(),
            "update server returned HTTP {}",
            response.status()
        );
        return Ok(response);
    }
    anyhow::bail!("too many update redirects")
}
pub(super) async fn bytes(
    client: &RoutedClient,
    url: &str,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut response = response(client, url).await?;
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= limit as u64),
        "update response too large"
    );
    let mut output = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            chunk.len() <= limit.saturating_sub(output.len()),
            "update response too large"
        );
        output.extend_from_slice(&chunk);
    }
    Ok(output)
}
pub(super) async fn manifest(
    client: &RoutedClient,
    config: &firemage_config::Updater,
) -> anyhow::Result<(Vec<u8>, firemage_update::Manifest)> {
    let signature = firemage_update::signature_url(&config.manifest_url)?;
    // Latest pointers change in two writes; retry the pair once without accepting unverified claims.
    for attempt in 0..2 {
        let bytes = bytes(
            client,
            &config.manifest_url,
            firemage_update::MANIFEST_MAX_BYTES,
        )
        .await?;
        let sig = self::bytes(client, signature.as_str(), 64).await?;
        match firemage_update::verify(&bytes, &sig, config.key()) {
            Ok(manifest) => return Ok((bytes, manifest)),
            Err(error) if attempt == 1 => return Err(error),
            Err(_) => {}
        }
    }
    unreachable!()
}
pub(super) async fn artifact(
    client: &RoutedClient,
    url: &str,
    artifact: &firemage_update::Artifact,
    staged: &tempfile::NamedTempFile,
) -> anyhow::Result<()> {
    let mut response = response(client, url).await?;
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|size| size == artifact.size),
        "release artifact length mismatch"
    );
    let mut file = tokio::fs::File::from_std(staged.reopen()?);
    let mut count = 0u64;
    let mut digest = Sha256::new();
    while let Some(chunk) = response.chunk().await? {
        count = count
            .checked_add(chunk.len() as u64)
            .context("release artifact length overflow")?;
        anyhow::ensure!(
            count <= artifact.size,
            "release artifact exceeds signed length"
        );
        digest.update(&chunk);
        file.write_all(&chunk).await?;
    }
    anyhow::ensure!(
        count == artifact.size && format!("{:x}", digest.finalize()) == artifact.sha256,
        "release artifact length or SHA-256 mismatch"
    );
    file.sync_all().await?;
    client.ensure_authorized().await?;
    Ok(())
}

/// Notes are optional presentation content; missing or mismatched bytes never authorize or block a binary.
pub(super) async fn notes(
    client: &RoutedClient,
    config: &firemage_config::Updater,
    manifest: &firemage_update::Manifest,
) -> Option<String> {
    let notes = manifest.notes.as_ref()?;
    let url = firemage_update::artifact_url(
        &config.artifact_url_template,
        &manifest.version,
        &notes.name,
    )
    .ok()?;
    let client = client
        .clone()
        .with_deadline(tokio::time::Instant::now() + std::time::Duration::from_secs(10));
    let bytes = bytes(
        &client,
        url.as_str(),
        firemage_update::NOTES_MAX_BYTES as usize,
    )
    .await
    .ok()?;
    firemage_update::ensure_content(&bytes, notes.size, &notes.sha256).ok()?;
    String::from_utf8(bytes).ok()
}
