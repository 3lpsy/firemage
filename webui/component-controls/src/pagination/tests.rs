use super::PageState;

#[test]
fn pages_bound_bad_preferences_empty_lists_and_deleted_final_rows() {
    assert_eq!(PageState::with_size(0).size, 10);
    assert_eq!(PageState::with_size(200).size, 200);
    assert_eq!(PageState::default().range(0), 0..0);
    let page = PageState { page: 9, size: 10 };
    assert_eq!(page.range(21), 20..21);
    assert_eq!(page.range(20), 10..20);
    assert_eq!(page.current(0), 1);
}

#[test]
fn numbered_buttons_are_bounded_and_keep_first_last_and_current() {
    for current in [1, 2, 50, 99, 100] {
        let state = PageState {
            page: current,
            size: 10,
        };
        let buttons = state.buttons(1000);
        assert!(buttons.len() <= 7);
        assert_eq!(buttons.first(), Some(&1));
        assert_eq!(buttons.last(), Some(&100));
        assert!(buttons.contains(&current));
        assert!(buttons.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
