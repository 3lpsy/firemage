use super::ensure_unique_host_names;

#[test]
fn colliding_host_network_names_are_refused() {
    let id = "01234567-89ab-4000-8000-000000000001";
    let same_prefix = "01234567-89cd-4000-8000-000000000002";
    let other = "fedcba98-76ab-4000-8000-000000000003";
    ensure_unique_host_names(id, [id, other]).unwrap();
    let error = ensure_unique_host_names(id, [other, same_prefix]).unwrap_err();
    assert!(error.to_string().contains(same_prefix));
}
