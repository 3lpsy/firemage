use crate::{AwsCredentials, MetadataProfile};
use serde::Deserialize;
use std::time::{Duration, SystemTime};

async fn bounded(response: reqwest::Response, maximum: usize) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(response.status().is_success(), "metadata request rejected");
    anyhow::ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= maximum as u64),
        "metadata response too large"
    );
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("metadata transfer failed"))?
    {
        anyhow::ensure!(
            chunk.len() <= maximum - bytes.len(),
            "metadata response too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
pub(crate) async fn fetch(
    client: &reqwest::Client,
    profile: &MetadataProfile,
) -> anyhow::Result<AwsCredentials> {
    fetch_routed(client, profile, None, &firemage_outbound::NoSecrets)
        .await
        .map(|resolved| resolved.0)
}

pub(crate) async fn fetch_routed(
    client: &reqwest::Client,
    profile: &MetadataProfile,
    route: Option<&dyn crate::MetadataRouteResolver>,
    secrets: &dyn firemage_request_signing::SecretResolver,
) -> anyhow::Result<(AwsCredentials, firemage_request_signing::ResolutionStamp)> {
    profile.ensure_valid().map_err(anyhow::Error::msg)?;
    let transport = crate::metadata_route::MetadataRequest::new(profile, route, secrets).await?;
    let origin = profile.endpoint.trim_end_matches('/');
    let token = bounded(
        transport
            .send(
                client
                    .put(format!("{origin}/latest/api/token"))
                    .header("x-aws-ec2-metadata-token-ttl-seconds", "60"),
            )
            .await?,
        4096,
    )
    .await?;
    let token = std::str::from_utf8(&token)?;
    anyhow::ensure!(
        !token.is_empty() && !token.chars().any(char::is_control),
        "invalid metadata token"
    );
    let mut token = reqwest::header::HeaderValue::from_str(token)?;
    token.set_sensitive(true);
    let roles = bounded(
        transport
            .send(
                client
                    .get(format!(
                        "{origin}/latest/meta-data/iam/security-credentials/"
                    ))
                    .header("x-aws-ec2-metadata-token", token.clone()),
            )
            .await?,
        1024,
    )
    .await?;
    let role = std::str::from_utf8(&roles)?.trim();
    anyhow::ensure!(
        !role.is_empty()
            && role.len() <= 128
            && role
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+=,.@_-".contains(&b)),
        "invalid metadata role response"
    );
    let body = bounded(
        transport
            .send(
                client
                    .get(format!(
                        "{origin}/latest/meta-data/iam/security-credentials/{role}"
                    ))
                    .header("x-aws-ec2-metadata-token", token.clone()),
            )
            .await?,
        65536,
    )
    .await?;
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Reply {
        code: String,
        access_key_id: String,
        secret_access_key: String,
        token: String,
        expiration: String,
    }
    let reply: Reply = serde_json::from_slice(&body)?;
    anyhow::ensure!(reply.code == "Success", "metadata credentials rejected");
    let expiration = chrono::DateTime::parse_from_rfc3339(&reply.expiration)?.timestamp();
    let expiration = SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(u64::try_from(expiration)?))
        .ok_or_else(|| anyhow::anyhow!("invalid credential expiry"))?;
    let result = AwsCredentials {
        access_key: reply.access_key_id,
        secret_key: reply.secret_access_key,
        session_token: Some(reply.token),
        expires_at: Some(expiration),
    };
    result.ensure_valid()?;
    anyhow::ensure!(
        result.is_fresh(),
        "metadata returned credentials near expiration"
    );
    Ok((result, transport.stamp()))
}

#[cfg(test)]
#[path = "tests/metadata_tests.rs"]
mod tests;
