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

// Completion removes the recovery pairs of earlier updates and keeps the recorded pair,
// anything recent, and unrelated or symlinked entries.
#[test]
fn completion_removes_only_earlier_recovery_pairs() {
    let data = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let day_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86400);
    let aged = |path: &std::path::Path| {
        std::fs::File::open(path)
            .unwrap()
            .set_modified(day_ago)
            .unwrap();
    };
    let recovery = data.path().join("update-recovery-current");
    let earlier = data.path().join("update-recovery-earlier");
    for directory in [&recovery, &earlier] {
        std::fs::create_dir(directory).unwrap();
        std::fs::write(directory.join("database.sqlite"), b"copy").unwrap();
    }
    aged(&earlier);
    let previous = bin.path().join(".firemage-update-current");
    let replaced = bin.path().join(".firemage-update-earlier");
    let unrelated = bin.path().join("firemage-tool");
    let link = bin.path().join(".firemage-update-link");
    for file in [&previous, &replaced, &unrelated] {
        std::fs::write(file, b"binary").unwrap();
    }
    aged(&replaced);
    aged(&unrelated);
    std::os::unix::fs::symlink(&unrelated, &link).unwrap();
    let mut journal = journal(UpdatePhase::Migrating, env!("CARGO_PKG_VERSION"));
    journal.executable = bin.path().join("firemage");
    journal.previous = previous.clone();
    journal.backup = recovery.join("database.sqlite");
    journal.save(data.path()).unwrap();
    UpdateJournal::mark_ready(data.path()).unwrap();
    assert!(!earlier.exists() && !replaced.exists());
    assert!(recovery.join("database.sqlite").exists() && previous.exists());
    assert!(unrelated.exists() && link.symlink_metadata().is_ok());
}
