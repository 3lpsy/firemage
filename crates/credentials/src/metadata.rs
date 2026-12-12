use crate::{AwsCredentials, MetadataProfile};
use serde::Deserialize;
use std::time::{Duration, SystemTime};

async fn bounded(response: reqwest::Response, maximum: usize) -> anyhow::Result<Vec<u8>> {
    firemage_trace_context::note_status(response.status().as_u16());
    if !(response.status().is_success()) {
        return Err(firemage_errors::upstream!("metadata request rejected"));
    };
    if !(response
        .content_length()
        .is_none_or(|size| size <= maximum as u64))
    {
        return Err(firemage_errors::upstream!("metadata response too large"));
    };
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| firemage_errors::upstream!("metadata transfer failed"))?
    {
        if !(chunk.len() <= maximum - bytes.len()) {
            return Err(firemage_errors::upstream!("metadata response too large"));
        };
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
    // The error can name the credential path, which holds the role.
    firemage_trace_context::Unit::new(firemage_trace_context::Operation::MetadataCredentials)
        .run_reported(
            fetch_routed_unit(client, profile, route, secrets),
            |_| "instance metadata request failed",
        )
        .await
}

async fn fetch_routed_unit(
    client: &reqwest::Client,
    profile: &MetadataProfile,
    route: Option<&dyn crate::MetadataRouteResolver>,
    secrets: &dyn firemage_request_signing::SecretResolver,
) -> anyhow::Result<(AwsCredentials, firemage_request_signing::ResolutionStamp)> {
    profile
        .ensure_valid()
        .map_err(|error| firemage_errors::invalid!("{error}"))?;
    let transport = crate::metadata_route::MetadataRequest::new(profile, route, secrets).await?;
    let origin = profile.endpoint.trim_end_matches('/');
    // The host only: the role name rides in the credential path.
    if let Some(host) = reqwest::Url::parse(origin)
        .ok()
        .as_ref()
        .and_then(reqwest::Url::host_str)
    {
        firemage_trace_context::note_peer(host, None);
    }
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
    if !(!token.is_empty() && !token.chars().any(char::is_control)) {
        return Err(firemage_errors::upstream!("invalid metadata token"));
    };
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
    if !(reply.code == "Success") {
        return Err(firemage_errors::upstream!("metadata credentials rejected"));
    };
    let expiration = chrono::DateTime::parse_from_rfc3339(&reply.expiration)?.timestamp();
    let expiration = SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(u64::try_from(expiration)?))
        .ok_or_else(|| firemage_errors::upstream!("invalid credential expiry"))?;
    let result = AwsCredentials {
        access_key: reply.access_key_id,
        secret_key: reply.secret_access_key,
        session_token: Some(reply.token),
        expires_at: Some(expiration),
    };
    result.ensure_valid()?;
    if !(result.is_fresh()) {
        return Err(firemage_errors::upstream!(
            "metadata returned credentials near expiration"
        ));
    };
    Ok((result, transport.stamp()))
}

#[cfg(test)]
mod tests;
