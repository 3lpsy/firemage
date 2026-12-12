use std::fmt;
use std::str::FromStr;

use dioxus::prelude::*;
use dioxus::router::{Routable, SiteMapSegment};

/// Path-based SPA route preserving query parameters for filters, OIDC errors, and telemetry.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    path: String,
    query: String,
}

impl FromStr for Route {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if !raw.starts_with('/') || raw.starts_with("//") {
            return Err("external URL");
        }
        let without_hash = raw.split('#').next().unwrap_or(raw);
        let (path, query) = without_hash.split_once('?').unwrap_or((without_hash, ""));
        if path == "/v1" || path.starts_with("/v1/") || path == "/api" || path.starts_with("/api/")
        {
            return Err("API URL");
        }
        Ok(Self {
            path: path.to_owned(),
            query: query.to_owned(),
        })
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path)?;
        if !self.query.is_empty() {
            write!(f, "?{}", self.query)?;
        }
        Ok(())
    }
}

impl Routable for Route {
    const SITE_MAP: &'static [SiteMapSegment] = &[];

    fn render(&self, level: usize) -> Element {
        match level {
            0 => rsx! { crate::Shell {} },
            _ => VNode::empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Route;
    use std::str::FromStr;

    #[test]
    fn parses_internal_paths_preserves_query_and_rejects_api_or_external_urls() {
        for raw in [
            "/",
            "/vms/demo/overview",
            "/?login_error=oidc",
            "/vms/worker/logs?level=warn&q=disk",
        ] {
            let route = Route::from_str(raw).unwrap();
            assert_eq!(route.to_string(), raw);
        }
        for rejected in [
            "https://example.com/vms",
            "//evil.example/vms",
            "/v1",
            "/v1/vms",
            "/api",
            "/api/missing",
        ] {
            assert!(Route::from_str(rejected).is_err(), "{rejected}");
        }
    }
}
