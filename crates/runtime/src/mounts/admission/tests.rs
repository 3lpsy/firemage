use super::*;
#[test]
fn unpublished_workers_count_toward_limit_and_failed_admission_releases_its_slot() {
    let ids = Reservations::default();
    let a = Reservation::reserve(ids.clone(), "a", 1, 3).unwrap();
    let b = Reservation::reserve(ids.clone(), "b", 1, 3).unwrap();
    assert!(Reservation::reserve(ids.clone(), "c", 1, 3).is_err());
    assert!(Reservation::reserve(ids.clone(), "a", 0, 3).is_err());
    drop(a);
    let _c = Reservation::reserve(ids.clone(), "c", 1, 3).unwrap();
    assert!(ids.lock().unwrap().contains("b"));
    drop(b);
}
