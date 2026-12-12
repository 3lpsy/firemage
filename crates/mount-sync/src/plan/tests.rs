use super::*;
use crate::{Side, validation::validate};
use firemage_mount_types::{Entry, Limits};

fn path(name: &str) -> RelativePath {
    RelativePath::new(name.as_bytes()).unwrap()
}

fn file(byte: u8, mode: u32, leader: Option<&str>) -> Entry {
    Entry {
        kind: EntryKind::File {
            size: 1,
            digest: [byte; 32],
        },
        mode,
        xattrs: [("user.note".into(), vec![byte])].into(),
        hardlink: leader.map(path),
        modified_ns: None,
    }
}

fn group(byte: u8, mode: u32) -> Manifest {
    [
        (path("a"), file(byte, mode, None)),
        (path("b"), file(byte, mode, Some("a"))),
    ]
    .into()
}

fn decision(path: RelativePath, entry: Entry) -> Decision {
    Decision {
        path,
        winner: Side::Source,
        entry: Some(entry),
        conflict: false,
    }
}

#[test]
fn explicit_group_replacement_keeps_selected_content_and_metadata() {
    let source = group(2, 0o644);
    let guest = group(1, 0o600);
    let decisions: Vec<_> = source
        .iter()
        .map(|(path, entry)| decision(path.clone(), entry.clone()))
        .collect();
    let plan = Plan::new(&source, &guest, &decisions);
    assert_eq!(plan.source, source);
    assert_eq!(plan.guest, source);
    validate(&plan.source, &Limits::default()).unwrap();
    validate(&plan.guest, &Limits::default()).unwrap();
}

#[test]
fn explicit_follower_replacement_stays_unlinked_with_its_selected_content() {
    let mut source = group(1, 0o644);
    let replacement = file(2, 0o644, None);
    source.insert(path("b"), replacement.clone());
    let guest = group(1, 0o600);
    let plan = Plan::new(&source, &guest, &[decision(path("b"), replacement.clone())]);
    assert_eq!(plan.source, source);
    assert_eq!(plan.guest[&path("a")], guest[&path("a")]);
    assert_eq!(plan.guest[&path("b")], replacement);
    validate(&plan.source, &Limits::default()).unwrap();
    validate(&plan.guest, &Limits::default()).unwrap();
}

#[test]
fn metadata_alignment_does_not_mask_conflicting_selected_contents() {
    let source = [
        (path("a"), file(2, 0o644, None)),
        (path("b"), file(1, 0o644, None)),
    ]
    .into();
    let guest = group(1, 0o600);
    // An incomplete decision set must remain invalid instead of changing the follower's bytes.
    let plan = Plan::new(
        &source,
        &guest,
        &[decision(path("a"), file(2, 0o644, None))],
    );
    assert_eq!(plan.guest[&path("a")].kind, source[&path("a")].kind);
    assert_eq!(plan.guest[&path("b")].kind, guest[&path("b")].kind);
    assert_eq!(plan.guest[&path("b")].hardlink, Some(path("a")));
    assert_eq!(
        validate(&plan.guest, &Limits::default())
            .unwrap_err()
            .to_string(),
        "mount hardlink leader missing or inconsistent"
    );
}
