use super::*;
use firemage_mount_types::{
    IssueSide, MountIssueIdentity, MountIssueWatch, RelativePath, ScanIssueCode,
};

struct ChangesDuringCapture(FilesystemEndpoint);
impl Endpoint for ChangesDuringCapture {
    fn scan(&mut self) -> io::Result<firemage_mount_types::Manifest> {
        self.0.scan()
    }
    fn read(
        &mut self,
        _: &RelativePath,
        _: &firemage_mount_types::Entry,
        _: &mut dyn io::Write,
    ) -> io::Result<()> {
        Err(firemage_mount_sync::changed("file changed during capture"))
    }
    fn apply(
        &mut self,
        path: &RelativePath,
        expected: Option<&firemage_mount_types::Entry>,
        desired: &firemage_mount_types::Entry,
        input: &mut dyn io::Read,
    ) -> io::Result<firemage_mount_types::Entry> {
        self.0.apply(path, expected, desired, input)
    }
    fn remove(
        &mut self,
        path: &RelativePath,
        expected: &firemage_mount_types::Entry,
    ) -> io::Result<()> {
        self.0.remove(path, expected)
    }
}

#[test]
fn capture_deferral_protects_watched_descendants_on_both_sides_after_a_complete_pass() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    std::fs::create_dir(source.path().join("busy")).unwrap();
    std::fs::write(source.path().join("busy/file"), b"changing").unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    service.source = Some(Box::new(ChangesDuringCapture(
        FilesystemEndpoint::open(source.path(), Limits::default(), Permissions::default()).unwrap(),
    )));
    let actor = Arc::new(crate::actor_state::ActorControl::default());
    let watch = MountIssueWatch {
        issues: [IssueSide::Source, IssueSide::Guest]
            .into_iter()
            .map(|side| MountIssueIdentity {
                side,
                path: RelativePath::new(b"busy/previous-wal").unwrap(),
                code: ScanIssueCode::Changed,
            })
            .collect(),
    };
    crate::diagnostic_watch::register(&actor, &service.status(), "vm".into(), watch).unwrap();
    service.actor = Some(actor);
    service.sync("vm", false).unwrap();
    let snapshot = &service.attachments["vm"].diagnostic;
    assert!(snapshot.scan_complete);
    assert!(service.source.as_ref().unwrap().skipped().is_empty());
    assert!(service.attachments["vm"].endpoint.skipped().is_empty());
    assert!(
        service
            .coordinator
            .is_deferred_path(&RelativePath::new(b"busy/previous-wal").unwrap())
    );
    let proof = snapshot.issue_resolution.as_ref().unwrap();
    assert_eq!(proof.resolved_mask, 0);
    assert!(!proof.all_clear);
    drop(service);
    assert!(guest_server.join().unwrap().is_err());
}

#[test]
fn a_completed_scan_resolves_watched_paths_beyond_both_display_caps() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut sockets = Vec::new();
    for name in std::iter::once("arg0".to_owned())
        .chain((0..80).map(|index| format!("socket-{index:03}")))
        .chain(std::iter::once("z-protected".into()))
    {
        sockets.push(std::os::unix::net::UnixListener::bind(source.path().join(name)).unwrap());
    }
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    let actor = Arc::new(crate::actor_state::ActorControl::default());
    let watch = MountIssueWatch {
        issues: ["arg0", "z-protected/child"]
            .into_iter()
            .map(|path| MountIssueIdentity {
                side: IssueSide::Source,
                path: RelativePath::new(path.as_bytes()).unwrap(),
                code: ScanIssueCode::UnsupportedType,
            })
            .collect(),
    };
    crate::diagnostic_watch::register(&actor, &service.status(), "vm".into(), watch.clone())
        .unwrap();
    service.actor = Some(actor);
    service.sync("vm", false).unwrap();
    let first = &service.attachments["vm"].diagnostic;
    assert!(first.scan_complete && first.issues_truncated);
    assert_eq!(first.issue_resolution.as_ref().unwrap().resolved_mask, 0);
    std::fs::remove_file(source.path().join("arg0")).unwrap();
    service.sync("vm", false).unwrap();
    let second = &service.attachments["vm"].diagnostic;
    assert!(second.scan_complete && second.issues_truncated);
    let proof = second.issue_resolution.as_ref().unwrap();
    assert!(proof.is_for(&watch));
    assert_eq!(
        proof.resolved_mask, 1,
        "repaired arg0 clears; an unseen skipped ancestor still protects its child"
    );
    assert!(!proof.all_clear);
    service.record_scan_diagnostics("vm", false);
    assert!(!service.attachments["vm"].diagnostic.scan_complete);
    assert!(
        service.attachments["vm"]
            .diagnostic
            .issue_resolution
            .is_none()
    );
    drop(service);
    assert!(guest_server.join().unwrap().is_err());
}

#[test]
fn poisoned_watches_disable_completion_and_active_status_discards_old_proof() {
    let source = tempfile::tempdir().unwrap();
    let guest = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let (mut service, guest_server) = service(
        source.path(),
        guest.path(),
        state.path(),
        true,
        Box::new(|_| Ok(false)),
    );
    let actor = Arc::new(crate::actor_state::ActorControl::default());
    service.actor = Some(actor.clone());
    service.sync("vm", false).unwrap();
    assert!(
        service.attachments["vm"]
            .diagnostic
            .issue_resolution
            .as_ref()
            .unwrap()
            .all_clear
    );
    *actor.active.lock().unwrap() = Some(crate::actor_state::ActiveWork {
        key: "sync".into(),
        context: firemage_mount_sync::OperationContext::new(&Limits::default(), None).unwrap(),
        preemptible: true,
        started: Instant::now(),
        attachment: Some("vm".into()),
        source_epoch: 0,
    });
    let active = crate::diagnostics::active_status(&service.status(), &actor);
    assert!(!active.diagnostics["vm"].scan_complete);
    assert!(active.diagnostics["vm"].issue_resolution.is_none());
    let poisoned = actor.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = poisoned.diagnostic_watches.lock().unwrap();
            panic!("injected watch poison");
        })
        .join()
        .is_err()
    );
    service.record_scan_diagnostics("vm", true);
    assert!(!service.attachments["vm"].diagnostic.scan_complete);
    assert!(
        service.attachments["vm"]
            .diagnostic
            .issue_resolution
            .is_none()
    );
    drop(service);
    assert!(guest_server.join().unwrap().is_err());
}
