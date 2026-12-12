#![cfg(test)]
#![allow(unsafe_code)]
use firemage_mount_fs::FilesystemEndpoint;
use firemage_mount_sync::Endpoint;
use firemage_mount_types::{Limits, Permissions, RelativePath, ScanIssueCode};
use std::fs::{self, File};

// This executable isolates the process-wide descriptor limit from other tests.
#[test]
fn supported_depth_and_over_depth_protection_fit_worker_descriptor_limit() {
    let mut original = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut original) },
        0
    );
    let limited = libc::rlimit {
        rlim_cur: 128,
        rlim_max: original.rlim_max,
    };
    let root = tempfile::tempdir().unwrap();
    let mut deepest = root.path().to_owned();
    for _ in 0..128 {
        deepest.push("d");
        fs::create_dir(&deepest).unwrap();
    }
    fs::write(root.path().join("healthy"), b"ok").unwrap();
    let mut endpoint =
        FilesystemEndpoint::open(root.path(), Limits::default(), Permissions::default()).unwrap();
    let occupied: Vec<_> = (0..64).map(|_| File::open("/dev/null").unwrap()).collect();
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limited) }, 0);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let manifest = endpoint.scan().unwrap();
        assert_eq!(manifest.len(), 129);
        assert!(
            manifest
                .contains_key(&RelativePath::new(vec![b"d".as_slice(); 128].join(&b'/')).unwrap())
        );
        assert!(endpoint.skipped().is_empty());
        fs::create_dir(deepest.join("d")).unwrap();
        let manifest = endpoint.scan().unwrap();
        assert!(manifest.contains_key(&RelativePath::new(b"healthy").unwrap()));
        assert_eq!(endpoint.skipped().len(), 1);
        assert_eq!(endpoint.skipped()[0].depth(), 128);
        assert!(!manifest.contains_key(&endpoint.skipped()[0]));
        assert!(
            endpoint
                .scan_issues()
                .iter()
                .any(|issue| issue.code == ScanIssueCode::PathLimit)
        );
    }));
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &original) },
        0
    );
    drop(occupied);
    if let Err(error) = outcome {
        std::panic::resume_unwind(error);
    }
}
