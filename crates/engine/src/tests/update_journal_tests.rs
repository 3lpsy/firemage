use crate::{UpdateJournal, UpdatePhase};

fn journal(phase: UpdatePhase, version: &str) -> UpdateJournal {
    UpdateJournal {
        staged: None,
        version: version.into(),
        executable: "/opt/app/firemage".into(),
        previous: "/opt/app/previous".into(),
        backup: "/data/backup.sqlite".into(),
        phase,
        message: String::new(),
    }
}

#[test]
fn interrupted_acceptance_is_visible_and_migration_never_allows_an_old_binary() {
    let directory = tempfile::tempdir().unwrap();
    for phase in [UpdatePhase::Preparing, UpdatePhase::Prepared] {
        journal(phase, "999.0.0").save(directory.path()).unwrap();
        UpdateJournal::before_database(directory.path()).unwrap();
        assert_eq!(
            UpdateJournal::read(directory.path())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Failed
        );
    }
    for phase in [UpdatePhase::Replaced, UpdatePhase::Migrating] {
        journal(phase.clone(), "999.0.0")
            .save(directory.path())
            .unwrap();
        assert!(UpdateJournal::before_database(directory.path()).is_err());
        assert_eq!(
            UpdateJournal::read(directory.path())
                .unwrap()
                .unwrap()
                .phase,
            phase
        );
    }
}

#[test]
fn replacement_checkpoint_precedes_migrations_and_completion_requires_readiness() {
    let directory = tempfile::tempdir().unwrap();
    for phase in [UpdatePhase::Prepared, UpdatePhase::Replaced] {
        journal(phase, env!("CARGO_PKG_VERSION"))
            .save(directory.path())
            .unwrap();
        UpdateJournal::before_database(directory.path()).unwrap();
        assert_eq!(
            UpdateJournal::read(directory.path())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Migrating
        );
        UpdateJournal::fail_before_restart(directory.path(), "test").unwrap();
        assert_eq!(
            UpdateJournal::read(directory.path())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Migrating
        );
        UpdateJournal::mark_ready(directory.path()).unwrap();
        assert_eq!(
            UpdateJournal::read(directory.path())
                .unwrap()
                .unwrap()
                .phase,
            UpdatePhase::Complete
        );
    }
}

#[test]
fn interrupted_download_removes_only_its_recorded_inode_and_keeps_previous_binary() {
    use std::os::unix::fs::MetadataExt;
    let directory = tempfile::tempdir().unwrap();
    for phase in [UpdatePhase::Downloading, UpdatePhase::Preparing] {
        let staged = directory.path().join(".firemage-update-stage");
        let previous = directory.path().join(".firemage-update-previous");
        std::fs::write(&staged, b"partial download").unwrap();
        std::fs::write(&previous, b"original binary").unwrap();
        let metadata = std::fs::metadata(&staged).unwrap();
        let mut journal = journal(phase, "999.0.0");
        journal.executable = directory.path().join("firemage");
        journal.previous = previous.clone();
        journal.staged = Some(crate::UpdateStage {
            path: staged.clone(),
            device: metadata.dev(),
            inode: metadata.ino(),
        });
        journal.save(directory.path()).unwrap();
        UpdateJournal::before_database(directory.path()).unwrap();
        assert!(!staged.exists());
        assert_eq!(std::fs::read(previous).unwrap(), b"original binary");
        let recovered = UpdateJournal::read(directory.path()).unwrap().unwrap();
        assert_eq!(recovered.phase, UpdatePhase::Failed);
        assert!(recovered.staged.is_none());
    }
}

#[test]
fn interrupted_stage_cleanup_refuses_a_changed_inode() {
    use std::os::unix::fs::MetadataExt;
    let directory = tempfile::tempdir().unwrap();
    let staged = directory.path().join(".firemage-update-stage");
    std::fs::write(&staged, b"stage").unwrap();
    let metadata = std::fs::metadata(&staged).unwrap();
    std::fs::rename(&staged, directory.path().join("retained-original-stage")).unwrap();
    std::fs::write(&staged, b"unrelated replacement").unwrap();
    let mut journal = journal(UpdatePhase::Downloading, "999.0.0");
    journal.executable = directory.path().join("firemage");
    journal.staged = Some(crate::UpdateStage {
        path: staged.clone(),
        device: metadata.dev(),
        inode: metadata.ino(),
    });
    journal.save(directory.path()).unwrap();
    assert!(UpdateJournal::before_database(directory.path()).is_err());
    assert_eq!(std::fs::read(staged).unwrap(), b"unrelated replacement");
}
