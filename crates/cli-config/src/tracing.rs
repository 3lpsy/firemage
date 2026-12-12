use std::path::PathBuf;

/// Single `[server.telemetry.tracing]` keys, laid over the table and `--telemetry`.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct TracingArgs {
    #[arg(long = "tracing-enabled", env = "FIREMAGE_TRACING_ENABLED")]
    pub enabled: Option<bool>,
    /// The collector's complete HTTPS traces URL.
    #[arg(long = "tracing-endpoint", env = "FIREMAGE_TRACING_ENDPOINT")]
    pub endpoint: Option<String>,
    /// A private JSON object of the headers each export carries.
    #[arg(long = "tracing-headers-file", env = "FIREMAGE_TRACING_HEADERS_FILE")]
    pub headers_file: Option<PathBuf>,
    #[arg(long = "tracing-sample-rate", env = "FIREMAGE_TRACING_SAMPLE_RATE")]
    pub sample_rate: Option<f64>,
    #[arg(long = "tracing-service-name", env = "FIREMAGE_TRACING_SERVICE_NAME")]
    pub service_name: Option<String>,
    #[arg(long = "tracing-environment", env = "FIREMAGE_TRACING_ENVIRONMENT")]
    pub environment: Option<String>,
}

impl From<TracingArgs> for firemage_config::TracingOverrides {
    fn from(args: TracingArgs) -> Self {
        Self {
            enabled: args.enabled,
            endpoint: args.endpoint,
            headers_file: args.headers_file,
            sample_rate: args.sample_rate,
            service_name: args.service_name,
            environment: args.environment,
        }
    }
}
