use super::*;

#[test]
fn provision_admits_only_listed_routes_and_methods() {
    let scope = ApiTokenScope::Provision;
    assert!(ensure_allowed(scope, &Method::POST, Some("/v1/manifests/bundle/apply")).is_ok());
    assert!(ensure_allowed(scope, &Method::GET, Some("/v1/vms/{id}/shell/ws")).is_err());
    assert!(ensure_allowed(scope, &Method::POST, Some("/v1/users")).is_err());
    assert!(ensure_allowed(scope, &Method::GET, Some("/v1/apitokens/{id}")).is_err());
    assert!(ensure_allowed(scope, &Method::POST, Some("/v1/apitokens/rotate")).is_ok());
    assert!(ensure_allowed(scope, &Method::GET, None).is_err());
    assert!(ensure_allowed(ApiTokenScope::Full, &Method::POST, Some("/v1/users")).is_ok());
}
