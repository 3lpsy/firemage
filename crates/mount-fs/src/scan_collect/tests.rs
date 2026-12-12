use super::sorted_difference;
use std::collections::BTreeSet;

#[test]
fn sorted_name_changes_match_set_semantics_with_duplicates_and_raw_bytes() {
    let listings: Vec<Vec<Vec<u8>>> = (0..27)
        .map(|mut counts| {
            let mut names = Vec::new();
            for name in [b"a".as_slice(), b"\x80", b"\xff"] {
                names.extend(std::iter::repeat_n(name.to_vec(), counts % 3));
                counts /= 3;
            }
            names
        })
        .collect();
    for before in &listings {
        for after in &listings {
            let left: BTreeSet<_> = before.iter().map(Vec::as_slice).collect();
            let right: BTreeSet<_> = after.iter().map(Vec::as_slice).collect();
            let expected: Vec<_> = left.symmetric_difference(&right).copied().collect();
            assert_eq!(
                sorted_difference(before, after).collect::<Vec<_>>(),
                expected,
                "before={before:?}, after={after:?}",
            );
        }
    }
}
