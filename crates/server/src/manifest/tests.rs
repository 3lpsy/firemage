use firemage_wire::{AppliedAction, AppliedResource, ManifestApplied};

// Secret sources, mounts, service maps and credential providers land with the labels and
// resource keys their single routes record.
#[test]
fn credential_bearing_sections_record_the_single_route_labels() {
    let applied = ManifestApplied {
        secret_sources: vec![AppliedResource::new(
            "vault-token",
            None,
            AppliedAction::Created,
        )],
        service_maps: vec![
            AppliedResource::new("api", Some("map-1".into()), AppliedAction::Unchanged),
            AppliedResource::new("web", Some("map-2".into()), AppliedAction::Updated),
        ],
        mounts: vec![AppliedResource::new(
            "work",
            Some("mount-1".into()),
            AppliedAction::Created,
        )],
        credential_providers: vec![AppliedResource::new(
            "vault",
            Some("provider-1".into()),
            AppliedAction::Updated,
        )],
        ..Default::default()
    };
    assert_eq!(
        super::entries_for(&applied),
        [
            ("secret.source", "vault-token"),
            ("service-map.update", "map-2"),
            ("mount.create", "mount-1"),
            ("credential-provider.update", "provider-1"),
        ]
    );
}
