use crate::Vault;
#[tokio::test]
async fn encrypted_values_are_owner_scoped_and_bound_to_their_names() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let alice = firemage_queries::add_user(&db, "alice".into(), None, true, None)
        .await
        .unwrap();
    let bob = firemage_queries::add_user(&db, "bob".into(), None, true, None)
        .await
        .unwrap();
    let vault = Vault::new(db.clone(), dir.path()).await.unwrap();
    vault
        .put(&alice.id, "key", "sensitive-value")
        .await
        .unwrap();
    // A resolved value prints redacted, so logging or a `{:?}` of a result cannot leak it.
    let resolved = vault.resolve(&alice.id, "key").await;
    assert!(!format!("{resolved:?}").contains("sensitive-value"));
    assert_eq!(resolved.unwrap().expose(), "sensitive-value");
    assert!(vault.resolve(&bob.id, "key").await.is_err());
    assert!(!vault.delete(&bob.id, "key").await.unwrap());
    assert!(vault.list(&bob.id).await.unwrap().is_empty());
    let row = firemage_queries::secret(&db, &alice.id, "key")
        .await
        .unwrap();
    assert!(!row.ciphertext.contains("sensitive-value"));
    firemage_queries::put_secret(&db, &bob.id, "key", row.ciphertext.clone())
        .await
        .unwrap();
    assert!(vault.resolve(&bob.id, "key").await.is_err());
    firemage_queries::put_secret(&db, &alice.id, "other", row.ciphertext)
        .await
        .unwrap();
    assert!(vault.resolve(&alice.id, "other").await.is_err());
    vault.put(&alice.id, "key", "new-value").await.unwrap();
    let reopened = Vault::new(db, dir.path()).await.unwrap();
    assert_eq!(
        reopened
            .resolve(&alice.id, "key")
            .await
            .unwrap()
            .into_inner(),
        "new-value"
    );
    assert!(reopened.delete(&alice.id, "key").await.unwrap());
}
/// New secret names follow the 0.23 alias rule; a secret stored before it can be rotated.
#[tokio::test]
async fn only_existing_secrets_keep_older_names() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let alice = firemage_queries::add_user(&db, "alice".into(), None, true, None)
        .await
        .unwrap();
    let vault = Vault::new(db.clone(), dir.path()).await.unwrap();
    let error = vault
        .put(&alice.id, "GITHUB_TOKEN", "value")
        .await
        .unwrap_err();
    assert!(
        error.to_string().starts_with("secret name must be"),
        "{error}"
    );
    firemage_queries::put_secret(&db, &alice.id, "GITHUB_TOKEN", "v1:00:00".into())
        .await
        .unwrap();
    vault
        .put(&alice.id, "GITHUB_TOKEN", "rotated")
        .await
        .unwrap();
    assert_eq!(
        vault
            .resolve(&alice.id, "GITHUB_TOKEN")
            .await
            .unwrap()
            .into_inner(),
        "rotated"
    );
    vault.put(&alice.id, "GITHUB-TOKEN", "new").await.unwrap();
}

#[test]
fn encryption_key_rejects_symlinks_and_public_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let key = crate::key::load(dir.path()).unwrap();
    assert_eq!(key.len(), 32);
    std::fs::set_permissions(
        dir.path().join("secrets.key"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(crate::key::load(dir.path()).is_err());
    let other = tempfile::tempdir().unwrap();
    symlink(
        dir.path().join("secrets.key"),
        other.path().join("secrets.key"),
    )
    .unwrap();
    assert!(crate::key::load(other.path()).is_err());
}

#[tokio::test]
async fn managed_material_is_bound_to_owner_identity_revision_and_purpose() {
    use firemage_wire::IdentityPurpose;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let vault = Vault::new(db, directory.path()).await.unwrap();
    let owner = "11111111-1111-4111-8111-111111111111";
    let identity = "22222222-2222-4222-8222-222222222222";
    let sealed = vault
        .seal_identity_material(
            owner,
            identity,
            1,
            IdentityPurpose::SshAuth,
            b"private-material",
        )
        .unwrap()
        .into_ciphertext();
    assert_eq!(
        vault
            .decrypt_identity_material(owner, identity, 1, IdentityPurpose::SshAuth, &sealed)
            .unwrap()
            .as_slice(),
        b"private-material"
    );
    assert!(
        vault
            .decrypt_identity_material(identity, identity, 1, IdentityPurpose::SshAuth, &sealed)
            .is_err()
    );
    assert!(
        vault
            .decrypt_identity_material(owner, owner, 1, IdentityPurpose::SshAuth, &sealed)
            .is_err()
    );
    assert!(
        vault
            .decrypt_identity_material(owner, identity, 2, IdentityPurpose::SshAuth, &sealed)
            .is_err()
    );
    assert!(
        vault
            .decrypt_identity_material(owner, identity, 1, IdentityPurpose::GitSigning, &sealed)
            .is_err()
    );
    assert!(
        vault
            .put(owner, "import", &"x".repeat(65537))
            .await
            .is_err()
    );
    assert!(!sealed.contains("private-material"));
}

mod remote;
