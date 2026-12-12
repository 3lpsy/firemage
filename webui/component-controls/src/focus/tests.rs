use super::*;

#[test]
fn steps_wrap_and_jump_to_either_end() {
    assert_eq!(step(Some(0), 3, Step::Next), Some(1));
    assert_eq!(step(Some(2), 3, Step::Next), Some(0));
    assert_eq!(step(Some(1), 3, Step::Previous), Some(0));
    assert_eq!(step(Some(0), 3, Step::Previous), Some(2));
    assert_eq!(step(Some(1), 3, Step::First), Some(0));
    assert_eq!(step(Some(1), 3, Step::Last), Some(2));
}

#[test]
fn unknown_focus_enters_at_the_matching_end() {
    assert_eq!(step(None, 3, Step::Next), Some(0));
    assert_eq!(step(None, 3, Step::Previous), Some(2));
    assert_eq!(step(Some(7), 3, Step::Next), Some(0));
    assert_eq!(step(Some(7), 3, Step::Previous), Some(2));
    assert_eq!(step(None, 0, Step::First), None);
    assert_eq!(step(Some(0), 0, Step::Next), None);
}
