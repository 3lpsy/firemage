use firemage_request_signing::{SigningConfig, ValueSource};
use std::time::{Duration, SystemTime};

/// Temporary credentials stay together; Debug and errors never reveal their values.
#[derive(Clone)]
pub struct AwsCredentials {
    pub access_key: String,
    pub secret_key: String,
    pub session_token: Option<String>,
    pub expires_at: Option<SystemTime>,
}
impl std::fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}
#[cfg(test)]
mod tests;

impl AwsCredentials {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.access_key.is_empty()
                && !self.secret_key.is_empty()
                && [&self.access_key, &self.secret_key]
                    .into_iter()
                    .all(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
                && self.session_token.as_ref().is_none_or(|s| !s.is_empty()
                    && s.len() <= 32768
                    && !s.chars().any(char::is_control))
                && self.expires_at.is_none_or(|t| t > SystemTime::now()),
            "invalid or expired AWS credentials"
        );
        Ok(())
    }
    pub fn is_fresh(&self) -> bool {
        self.expires_at.is_none_or(|t| {
            t.duration_since(SystemTime::now())
                .is_ok_and(|d| d > Duration::from_secs(60))
        })
    }
    pub fn signing(&self, region: &str) -> SigningConfig {
        SigningConfig::AwsSigv4 {
            region: region.into(),
            service: "s3".into(),
            access_key: ValueSource::Secret {
                secret: "access-key".into(),
                prefix: String::new(),
            },
            secret_key: ValueSource::Secret {
                secret: "secret-key".into(),
                prefix: String::new(),
            },
            session_token: self.session_token.as_ref().map(|_| ValueSource::Secret {
                secret: "session-token".into(),
                prefix: String::new(),
            }),
        }
    }
}

#[async_trait::async_trait]
impl firemage_request_signing::SecretResolver for AwsCredentials {
    async fn resolve(
        &self,
        name: &str,
    ) -> anyhow::Result<firemage_request_signing::Secret<String>> {
        self.ensure_valid()?;
        let value = match name {
            "access-key" => self.access_key.clone(),
            "secret-key" => self.secret_key.clone(),
            "session-token" => self
                .session_token
                .clone()
                .ok_or_else(|| anyhow::anyhow!("AWS session token unavailable"))?,
            _ => anyhow::bail!("unknown AWS credential component"),
        };
        Ok(firemage_request_signing::Secret::new(value))
    }
}
