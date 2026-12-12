use super::*;

fn attachments(path_bytes: usize) -> Vec<AttachmentDefinition> {
    (0..MAX_MOUNT_STATUS_BINDINGS)
        .map(|index| AttachmentDefinition {
            mount_id: format!("00000000-0000-4000-8000-{index:012x}"),
            guest_path: format!("/workspace-{index}/{}", "x".repeat(path_bytes)),
            startup: Default::default(),
            direction: Default::default(),
            read_only: false,
            permissions: Default::default(),
        })
        .collect()
}

#[test]
fn maximum_progress_budget_rejects_oversized_identity_sets_before_boot() {
    ensure_mount_progress_capacity(&attachments(1024)).unwrap();
    assert!(ensure_mount_progress_capacity(&attachments(2048)).is_err());
    assert!(ensure_mount_progress_capacity(&attachments(2048)[..1]).is_ok());
    // Escaping expands valid path bytes; the measured bound includes that expansion.
    let mut escaped = attachments(1024);
    for attachment in &mut escaped {
        attachment.guest_path = format!("/workspace-{}{}", attachment.mount_id, "\"".repeat(1024));
    }
    assert!(ensure_mount_progress_capacity(&escaped).is_err());
}
