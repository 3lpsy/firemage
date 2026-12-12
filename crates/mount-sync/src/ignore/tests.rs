use super::{IgnoreRules, is_match};
#[test]
fn trailing_slash_ignores_directory_subtrees() {
    let rules = IgnoreRules::new(&["target/".into(), "vendor/generated/".into()]).unwrap();
    for path in [
        "target",
        "target/file",
        "nested/target/file",
        "vendor/generated/file",
    ] {
        assert!(rules.is_ignored_bytes(path.as_bytes()));
    }
    assert!(!rules.is_ignored_bytes(b"nested/vendor/generated/file"));
    assert!(!rules.is_ignored_bytes(b"target-other/file"));
}
#[test]
fn default_rules_cover_common_credential_files() {
    let rules = IgnoreRules::new(&firemage_mount_types::default_ignore_patterns()).unwrap();
    for path in [
        ".env.local",
        "app/.env.production",
        ".envrc",
        "a/.npmrc",
        ".netrc",
    ] {
        assert!(rules.is_ignored_bytes(path.as_bytes()), "{path}");
    }
    for path in ["environment", "src/.environment.ts", "env"] {
        assert!(!rules.is_ignored_bytes(path.as_bytes()), "{path}");
    }
}
#[test]
fn wildcard_matching() {
    assert!(is_match(b"target/*", b"target/a/b"));
    assert!(is_match(b"*.tmp", b"a.tmp"));
    assert!(!is_match(b"*.tmp", b"a.txt"));
}

fn rules(patterns: &[&str]) -> IgnoreRules {
    IgnoreRules::new(&patterns.iter().map(|p| (*p).into()).collect::<Vec<_>>()).unwrap()
}

#[test]
fn ordered_exceptions_restore_paths_and_later_rules_exclude_them_again() {
    let selected = rules(&["ios/build", "!ios/build/device-testing.zip"]);
    assert!(!selected.is_ignored_bytes(b"ios/build/device-testing.zip"));
    assert!(selected.is_ignored_bytes(b"ios/build/other.zip"));
    assert!(selected.is_ignored_bytes(b"ios/build"));
    assert!(selected.is_exception_parent(b"ios/build"));
    assert!(!selected.is_exception_parent(b"ios/build/unrelated"));
    assert!(!selected.is_exception_parent(b"ios/build/device"));
    let reversed = rules(&["!ios/build/device-testing.zip", "ios/build"]);
    assert!(reversed.is_ignored_bytes(b"ios/build/device-testing.zip"));
    assert!(!reversed.is_exception_parent(b"ios/build"));
    let last = rules(&["ios/build", "!ios/build/*.zip", "ios/build/private.zip"]);
    assert!(!last.is_ignored_bytes(b"ios/build/device-testing.zip"));
    assert!(last.is_ignored_bytes(b"ios/build/private.zip"));
}

#[test]
fn escaped_bang_is_literal_and_include_bangs_keep_their_existing_meaning() {
    let excluded = rules(&[r"\!important"]);
    assert!(excluded.is_ignored_bytes(b"nested/!important"));
    assert!(!excluded.is_ignored_bytes(b"important"));
    assert!(excluded.is_ordered_ignore_required());
    assert!(!rules(&[r"\!important", "!!important"]).is_ignored_bytes(b"!important"));
    let include = IgnoreRules::for_includes(&["!important".into(), r"\!literal".into()]).unwrap();
    assert!(include.is_ignored_bytes(b"!important"));
    assert!(include.is_ignored_bytes(br"\!literal"));
    assert!(!include.is_ignored_bytes(b"important"));
    assert!(!include.is_ordered_ignore_required());
}

#[test]
fn exception_traversal_uses_component_boundaries_and_handles_wildcards() {
    let exact = rules(&["**", "!ios/build/device-testing.zip"]);
    for path in [b"ios".as_slice(), b"ios/build"] {
        assert!(exact.is_exception_parent(path));
    }
    for path in [
        b"io".as_slice(),
        b"ios/other",
        b"ios/build/other",
        b"ios/building",
    ] {
        assert!(!exact.is_exception_parent(path));
    }
    let wildcard = rules(&["**", "!ios/build*/artifact?.zip"]);
    for path in [b"ios".as_slice(), b"ios/build", b"ios/build-debug"] {
        assert!(wildcard.is_exception_parent(path));
    }
    assert!(!wildcard.is_exception_parent(b"android"));
    assert!(rules(&["**", "!*.zip"]).is_exception_parent(b"any/depth"));
}

#[test]
fn private_names_cannot_be_restored_or_traversed() {
    let selected = rules(&["**", "!**"]);
    for path in [
        b".firemage-stage-private".as_slice(),
        b"a/.firemage-link-private/file",
    ] {
        assert!(selected.is_ignored_bytes(path));
        assert!(!selected.is_exception_parent(path));
    }
    assert!(!selected.is_ignored_bytes(b"normal/\xff"));
}

#[test]
fn invalid_exceptions_are_rejected_without_changing_include_validation() {
    for pattern in ["!", "!///"] {
        assert!(IgnoreRules::new(&[pattern.into()]).is_err());
        assert!(IgnoreRules::for_includes(&[pattern.into()]).is_ok());
    }
    assert!(IgnoreRules::new(&[r"\!".into()]).is_ok());
}
