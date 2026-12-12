use crate::Follow;

#[test]
fn scrolling_away_pauses_and_counts_arrivals_until_the_reader_returns() {
    let mut follow = Follow::default();
    follow.on_arrivals(3);
    assert_eq!(
        (follow.is_following(), follow.label()),
        (true, "Following".into())
    );
    follow.on_scroll(false);
    assert_eq!(follow.label(), "Paused");
    follow.on_arrivals(2);
    follow.on_arrivals(2);
    assert_eq!(
        (follow.unseen(), follow.label()),
        (4, "Paused, 4 new".into())
    );
    follow.on_scroll(false);
    assert_eq!(
        follow.unseen(),
        4,
        "scrolling within the history keeps the count"
    );
    follow.on_scroll(true);
    assert_eq!(follow, Follow::default());
}

#[test]
fn jump_to_latest_follows_again_and_forgets_the_count() {
    let mut follow = Follow::default();
    follow.on_scroll(false);
    follow.on_arrivals(7);
    follow.jump();
    assert!(follow.is_following());
    assert_eq!(follow.unseen(), 0);
}
