use super::changed_lines;

#[test]
fn edits_mark_only_the_lines_they_touch() {
    assert!(changed_lines("a\nb\nc", "a\nb\nc").is_empty());
    assert_eq!(changed_lines("a\nb\nc\nd", "a\nB\nc\nD"), vec![1..2, 3..4]);
    assert_eq!(changed_lines("a\nb\nc", "a\nb\nx\ny\nc"), vec![2..4]);
    assert_eq!(changed_lines("a\nb", "a\nb\n"), vec![2..3]);
}

#[test]
fn deletions_mark_the_following_line() {
    assert_eq!(changed_lines("a\nb\nc", "a\nc"), vec![1..2]);
    assert_eq!(changed_lines("a\nb", "a"), vec![0..1]);
    assert_eq!(changed_lines("a", ""), vec![0..1]);
}
