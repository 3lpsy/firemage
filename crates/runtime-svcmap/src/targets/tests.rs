use super::*;
fn target(vm: &str, run: &str) -> Target {
    Target {
        cancel: tokio_util::sync::CancellationToken::new(),
        tasks: tokio_util::task::TaskTracker::new(),
        vm_id: vm.into(),
        run_id: Some(run.into()),
        pid: 123,
        process_start: "456".into(),
        gateway: "10.0.0.1".parse().unwrap(),
        address: "10.0.0.2".parse().unwrap(),
        port: 8080,
    }
}
#[test]
fn lifecycle_updates_cancel_only_changed_route_and_preserve_siblings() {
    let a = target("a", "run1");
    let b = target("b", "run1");
    let mut current = BTreeMap::from([("a".into(), a.clone()), ("b".into(), b.clone())]);
    let _ = replace(
        &mut current,
        BTreeMap::from([("b".into(), target("b", "run1"))]),
    );
    assert!(a.cancel.is_cancelled());
    assert!(!b.cancel.is_cancelled());
    let _ = replace(
        &mut current,
        BTreeMap::from([
            ("a".into(), target("a", "run2")),
            ("b".into(), target("b", "run1")),
        ]),
    );
    assert!(a.cancel.is_cancelled());
    assert!(!current["a"].cancel.is_cancelled());
    assert!(!b.cancel.is_cancelled());
    current["b"].cancel.cancel();
    assert!(b.cancel.is_cancelled());
}
