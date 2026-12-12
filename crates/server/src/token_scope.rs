use axum::http::Method;
use firemage_wire::ApiTokenScope;

/// Routes a `provision` token may call: the declarative configuration surface and the host
/// updater, never shells, files, snapshots, VM actions or user management.
const PROVISION: &[(&str, &[Method])] = &[
    ("/v1/me", &[Method::GET]),
    ("/v1/manifests/apply", &[Method::POST]),
    ("/v1/manifests/preflight", &[Method::POST]),
    ("/v1/manifests/bundle/plan", &[Method::POST]),
    ("/v1/manifests/bundle/apply", &[Method::POST]),
    ("/v1/secrets", &[Method::GET]),
    ("/v1/secrets/{name}", &[Method::PUT, Method::DELETE]),
    ("/v1/secrets/{name}/source", &[Method::PUT]),
    ("/v1/identities", &[Method::GET]),
    ("/v1/identities/import", &[Method::POST]),
    (
        "/v1/identities/{id}",
        &[Method::GET, Method::PATCH, Method::DELETE],
    ),
    ("/v1/identities/{id}/rotate", &[Method::POST]),
    ("/v1/assets", &[Method::GET]),
    ("/v1/kernels", &[Method::GET]),
    ("/v1/host/updates/status", &[Method::GET]),
    ("/v1/host/updates/check", &[Method::POST]),
    ("/v1/host/updates/install", &[Method::POST]),
    ("/v1/config", &[Method::GET, Method::PUT]),
    ("/v1/config/validate", &[Method::POST]),
    ("/v1/apitokens", &[Method::GET, Method::POST]),
    ("/v1/apitokens/rotate", &[Method::POST]),
    ("/v1/apitokens/{id}", &[Method::DELETE]),
];

/// Refuses a request the credential's scope does not cover; `route` is the matched template.
pub(crate) fn ensure_allowed(
    scope: ApiTokenScope,
    method: &Method,
    route: Option<&str>,
) -> anyhow::Result<()> {
    let allowed = match scope {
        ApiTokenScope::Full => true,
        ApiTokenScope::Provision => route.is_some_and(|route| {
            PROVISION
                .iter()
                .any(|(path, methods)| *path == route && methods.contains(method))
        }),
    };
    firemage_errors::ensure_permitted!(allowed, "this token's scope does not allow this request");
    Ok(())
}

#[cfg(test)]
mod tests;
