use firemage_errors::{ExpectedContext, Kind};
use firemage_outbound::RoutedClient;
use firemage_trace_context::{Operation, Unit, note_peer, note_resends, note_status};

/// The closing line of a failed release call: its error names the release URL.
const RELEASE_FAILED: &str = "release server request failed";
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

pub(super) async fn response(
    client: &RoutedClient,
    url: &str,
) -> anyhow::Result<reqwest::Response> {
    let mut url = firemage_update::ensure_https(url)?;
    for hop in 0..=5u32 {
        // The host only: an artifact URL template may carry a token in its path.
        if let Some(host) = url.host_str() {
            note_peer(host, None);
        }
        note_resends(hop);
        let mut request = reqwest::Request::new(reqwest::Method::GET, url.clone());
        request
            .headers_mut()
            .insert(reqwest::header::CACHE_CONTROL, "no-cache".parse()?);
        let response = client.execute(request).await?;
        note_status(response.status().as_u16());
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .expected(Kind::Upstream, "update redirect has no location")?
                .to_str()?;
            url = firemage_update::ensure_https(url.join(location)?.as_str())?;
            continue;
        }
        if !response.status().is_success() {
            return Err(firemage_errors::upstream!(
                "update server returned HTTP {}",
                response.status()
            ));
        }
        return Ok(response);
    }
    Err(firemage_errors::upstream!("too many update redirects"))
}
pub(super) async fn bytes(
    client: &RoutedClient,
    url: &str,
    limit: usize,
) -> anyhow::Result<Vec<u8>> {
    Unit::new(Operation::UpdateCheck)
        .run_reported(bytes_unit(client, url, limit), |_| RELEASE_FAILED)
        .await
}

async fn bytes_unit(client: &RoutedClient, url: &str, limit: usize) -> anyhow::Result<Vec<u8>> {
    let mut response = response(client, url).await?;
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(firemage_errors::upstream!("update response too large"));
    }
    let mut output = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > limit.saturating_sub(output.len()) {
            return Err(firemage_errors::upstream!("update response too large"));
        }
        output.extend_from_slice(&chunk);
    }
    Ok(output)
}
pub(super) async fn selected_manifest(
    client: &RoutedClient,
    config: &firemage_config::Updater,
    version: Option<&str>,
) -> anyhow::Result<(Vec<u8>, firemage_update::Manifest)> {
    let url = match version {
        None => config.manifest_url.clone(),
        Some(version) => {
            firemage_update::release_manifest_url(&config.artifact_url_template, version)?
                .to_string()
        }
    };
    let signature = firemage_update::signature_url(&url)?;
    // Latest pointers change in two writes; retry the pair once without accepting unverified claims.
    for attempt in 0..2 {
        let bytes = bytes(client, &url, firemage_update::MANIFEST_MAX_BYTES).await?;
        let sig = self::bytes(client, signature.as_str(), 64).await?;
        match firemage_update::verify(&bytes, &sig, config.key()) {
            Ok(manifest) => {
                if let Some(version) = version {
                    manifest.ensure_version(version)?;
                }
                return Ok((bytes, manifest));
            }
            Err(error) if attempt == 1 => return Err(firemage_errors::mark(Kind::Upstream, error)),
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
    let download = artifact_unit(client, url, artifact, staged);
    Unit::new(Operation::UpdateDownload)
        .run_reported(download, |_| RELEASE_FAILED)
        .await
}

async fn artifact_unit(
    client: &RoutedClient,
    url: &str,
    artifact: &firemage_update::Artifact,
    staged: &tempfile::NamedTempFile,
) -> anyhow::Result<()> {
    let mut response = response(client, url).await?;
    if response
        .content_length()
        .is_some_and(|size| size != artifact.size)
    {
        return Err(firemage_errors::upstream!(
            "release artifact length mismatch"
        ));
    }
    let mut file = tokio::fs::File::from_std(staged.reopen()?);
    let mut count = 0u64;
    let mut digest = Sha256::new();
    while let Some(chunk) = response.chunk().await? {
        count = count
            .checked_add(chunk.len() as u64)
            .expected(Kind::Upstream, "release artifact length overflow")?;
        if count > artifact.size {
            return Err(firemage_errors::upstream!(
                "release artifact exceeds signed length"
            ));
        }
        digest.update(&chunk);
        file.write_all(&chunk).await?;
    }
    if count != artifact.size || format!("{:x}", digest.finalize()) != artifact.sha256 {
        return Err(firemage_errors::upstream!(
            "release artifact length or SHA-256 mismatch"
        ));
    }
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
