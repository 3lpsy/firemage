use super::line_column;

#[test]
fn caret_offsets_count_utf16_units() {
    let text = "ab\n🐈x\n";
    assert_eq!(line_column(text, 0), (1, 1));
    assert_eq!(line_column(text, 2), (1, 3));
    assert_eq!(line_column(text, 3), (2, 1));
    // The cat is two UTF-16 units but one column.
    assert_eq!(line_column(text, 5), (2, 2));
    assert_eq!(line_column(text, 7), (3, 1));
    assert_eq!(line_column(text, 99), (3, 1));
}

#[test]
fn gutter_draws_a_bounded_window_from_the_scroll_offset() {
    use super::visible_lines;
    assert_eq!(visible_lines(0, 3), 0..3);
    assert_eq!(visible_lines(-5, 3), 0..3);
    assert_eq!(visible_lines(2170, 30_000), 100..340);
    assert_eq!(visible_lines(1_000_000, 50), 49..50);
}
