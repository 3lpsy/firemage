use super::*;
use firemage_mount_sync::{WorkInterruption, changed, work_interruption};

#[test]
fn expected_cancellation_and_file_races_do_not_poison_local_source() {
    let root = tempfile::tempdir().unwrap();
    let failed = Arc::new(AtomicBool::new(false));
    let source = TrackedSource {
        endpoint: firemage_mount_fs::FilesystemEndpoint::open(
            root.path(),
            Default::default(),
            Default::default(),
        )
        .unwrap(),
        failed: failed.clone(),
    };
    for error in [
        changed("file changed"),
        work_interruption(WorkInterruption::Canceled),
        work_interruption(WorkInterruption::Yielded),
        work_interruption(WorkInterruption::BudgetExhausted),
    ] {
        assert!(source.observed::<()>("scan", Err(error)).is_err());
        assert!(!failed.load(Ordering::Acquire));
    }
    source
        .observed::<()>(
            "scan",
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "source denied",
            )),
        )
        .unwrap_err();
    assert!(failed.load(Ordering::Acquire));
}
