use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Telemetry {
    pub tracing: TracingSettings,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TracingSettings {
    pub enabled: bool,
    pub endpoint: String,
    pub headers_file: Option<PathBuf>,
    pub sample_rate: f64,
    pub service_name: String,
    pub environment: String,
}

impl Default for TracingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            headers_file: None,
            sample_rate: 0.1,
            service_name: "firemage".into(),
            environment: "production".into(),
        }
    }
}

impl TracingSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        let endpoint = url::Url::parse(&self.endpoint)
            .map_err(|_| "telemetry.tracing.endpoint must be a credential-free HTTPS URL")?;
        if endpoint.scheme() != "https"
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || self.endpoint.chars().any(char::is_whitespace)
        {
            return Err("telemetry.tracing.endpoint must be a credential-free HTTPS URL".into());
        }
        if !self.sample_rate.is_finite() || !(0.0..=1.0).contains(&self.sample_rate) {
            return Err("telemetry.tracing.sample_rate must be a finite ratio from 0 to 1".into());
        }
        for (field, value) in [
            ("service_name", &self.service_name),
            ("environment", &self.environment),
        ] {
            if value.is_empty()
                || value.len() > 64
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            {
                return Err(format!(
                    "telemetry.tracing.{field} must be a bounded identifier"
                ));
            }
        }
        Ok(())
    }

    /// The startup line. It names neither the endpoint nor a header.
    pub fn describe(&self) -> String {
        if self.enabled {
            format!(
                "on, service {}, environment {}, sample rate {}",
                self.service_name, self.environment, self.sample_rate
            )
        } else {
            "off".to_owned()
        }
    }
}

/// Single tracing keys from the environment or flags (`FIREMAGE_TRACING_ENABLED`, ...), laid
/// over the `[server.telemetry.tracing]` table key by key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TracingOverrides {
    pub enabled: Option<bool>,
    pub endpoint: Option<String>,
    pub headers_file: Option<PathBuf>,
    pub sample_rate: Option<f64>,
    pub service_name: Option<String>,
    pub environment: Option<String>,
}

impl TracingOverrides {
    /// Keeps each key set here and takes the rest from `other`.
    pub fn or(self, other: Self) -> Self {
        Self {
            enabled: self.enabled.or(other.enabled),
            endpoint: self.endpoint.or(other.endpoint),
            headers_file: self.headers_file.or(other.headers_file),
            sample_rate: self.sample_rate.or(other.sample_rate),
            service_name: self.service_name.or(other.service_name),
            environment: self.environment.or(other.environment),
        }
    }

    fn apply(&self, settings: TracingSettings) -> TracingSettings {
        let overrides = self.clone();
        TracingSettings {
            enabled: overrides.enabled.unwrap_or(settings.enabled),
            endpoint: overrides.endpoint.unwrap_or(settings.endpoint),
            headers_file: overrides.headers_file.or(settings.headers_file),
            sample_rate: overrides.sample_rate.unwrap_or(settings.sample_rate),
            service_name: overrides.service_name.unwrap_or(settings.service_name),
            environment: overrides.environment.unwrap_or(settings.environment),
        }
    }
}

impl crate::Server {
    /// The `[server.telemetry.tracing]` table with the single-key overrides laid over it.
    pub fn telemetry(&self) -> Telemetry {
        let telemetry = self.telemetry.clone().unwrap_or_default();
        Telemetry {
            tracing: self.tracing_overrides.apply(telemetry.tracing),
        }
    }
}
