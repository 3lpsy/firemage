use crate::SigningConfig;

/// Every header name `apply` writes for `signing`; injected header names come from the
/// caller's map. Monitoring redacts these in captured requests before injection runs.
pub fn written_headers(signing: Option<&SigningConfig>) -> Vec<http::header::HeaderName> {
    let names: &[&str] = match signing {
        Some(SigningConfig::AwsSigv4 { .. } | SigningConfig::AwsProvider { .. }) => &[
            "authorization",
            "x-amz-date",
            "x-amz-security-token",
            "x-amz-content-sha256",
        ],
        Some(SigningConfig::HmacSha256 { header, .. }) => {
            return ["x-firemage-date", header.as_str()]
                .into_iter()
                .filter_map(|name| http::header::HeaderName::from_bytes(name.as_bytes()).ok())
                .collect();
        }
        None => &[],
    };
    names
        .iter()
        .filter_map(|name| http::header::HeaderName::from_bytes(name.as_bytes()).ok())
        .collect()
}
