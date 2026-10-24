use super::*;
use firemage_mount_types::{
    AttachmentDefinition, Direction, GuestAttachmentConfig, Limits, Permissions,
};

fn binding(id: &str, path: &str, read_only: bool) -> Binding {
    Binding {
        generation: 1,
        config: GuestAttachmentConfig {
            attachment: AttachmentDefinition {
                mount_id: id.into(),
                guest_path: path.into(),
                direction: Direction::HostToVm,
                read_only,
                startup: Default::default(),
                permissions: Permissions::default(),
            },
            limits: Limits::default(),
            include: firemage_mount_types::default_include_patterns(),
            ignore: vec![],
        },
    }
}

#[test]
fn live_bindings_keep_boot_views_and_allow_revocation_without_reopening_writes() {
    let views = Views {
        boot: "boot".into(),
        roots: BTreeMap::from([(
            "readonly".into(),
            View {
                destination: "/input".into(),
                backing: format!("{}/{}", storage::DIRECTORY, uuid::Uuid::new_v4()),
                device: 1,
                inode: 2,
                original_mount: 3,
                backing_mount: 4,
                destination_mount: 5,
            },
        )]),
    };
    let mut unchanged = binding("readonly", "/input", true);
    unchanged.generation += 1;
    unchanged.config.ignore.push("build".into());
    assert!(
        views
            .ensure_bindings(&[unchanged, binding("writable", "/output", false)])
            .is_ok()
    );
    assert!(views.ensure_bindings(&[]).is_ok());
    let replacement = binding("readonly", "/after-revoke", false);
    assert!(views.ensure_bindings(&[replacement]).is_err());
    for changed in [
        binding("new", "/new", true),
        binding("readonly", "/input", false),
        binding("readonly", "/moved", true),
        binding("readonly", "/moved", false),
        binding("other", "/input", false),
        binding("other", "/input/child", false),
    ] {
        assert!(views.ensure_bindings(&[changed]).is_err());
    }
}

#[test]
fn backing_paths_are_private_single_generated_components() {
    assert!(storage::is_backing_path(&format!(
        "{}/{}",
        storage::DIRECTORY,
        uuid::Uuid::new_v4()
    )));
    for suffix in ["..", "nested/name", "views.json", "not-an-id"] {
        assert!(!storage::is_backing_path(&format!(
            "{}/{suffix}",
            storage::DIRECTORY
        )));
    }
}
