use super::*;

#[test]
fn hidden_changed_issue_still_requests_an_immediate_rescan() {
    let mut state = ScanState::default();
    for index in 0..64 {
        state.protect(
            RelativePath::new(format!("socket-{index}").into_bytes()).unwrap(),
            ScanIssueCode::UnsupportedType,
            "Unsupported file type.",
        );
    }
    assert!(!state.is_changed);
    state.protect(
        RelativePath::new(b"changing").unwrap(),
        ScanIssueCode::Changed,
        "Directory entry changed during scan; retrying.",
    );
    assert_eq!(state.issues.len(), 64);
    assert_eq!(state.skipped.len(), 65);
    assert!(state.is_changed);
    assert_eq!(state.deferred.len(), 1);
    assert!(
        state
            .deferred
            .contains(&RelativePath::new(b"changing").unwrap())
    );
}

#[test]
fn unreadable_entries_preserve_facts_but_known_oversized_entries_do_not() {
    let mut state = ScanState::default();
    let unreadable = RelativePath::new(b"unreadable").unwrap();
    let oversized = RelativePath::new(b"oversized").unwrap();
    state
        .defer(&unreadable, io::Error::from_raw_os_error(libc::EACCES))
        .unwrap();
    state
        .defer(
            &oversized,
            io::Error::new(io::ErrorKind::FileTooLarge, "metadata exceeds limit"),
        )
        .unwrap();
    assert_eq!(state.skipped.len(), 2);
    assert_eq!(state.deferred, BTreeSet::from([unreadable]));
}

#[test]
fn disappearing_files_explain_the_retry_and_preserve_the_path() {
    let mut state = ScanState::default();
    let path = RelativePath::new(b".codex/state.sqlite-wal").unwrap();
    state
        .defer(&path, io::Error::from_raw_os_error(libc::ENOENT))
        .unwrap();
    assert!(state.deferred.contains(&path));
    assert_eq!(state.issues[0].code, ScanIssueCode::Changed);
    assert_eq!(
        state.issues[0].message,
        "File disappeared or changed type during synchronization. It will be checked again automatically."
    );
}
