use super::*;
#[test]
fn page_bounds_and_search_are_validated() {
    for size in [10, 25, 50, 100, 200, 500] {
        assert!(
            PageQuery {
                per_page: size,
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
    for size in [0, 9, 501, u64::MAX] {
        assert!(
            PageQuery {
                per_page: size,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        PageQuery {
            page: 0,
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        PageQuery {
            search: "a\0b".into(),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        PageQuery {
            search: "a".repeat(257),
            ..Default::default()
        }
        .validate()
        .is_err()
    );
    let query = PageQuery {
        page: 99,
        ..Default::default()
    };
    assert_eq!((query.current(11), query.offset(11)), (2, 10));
    assert_eq!((query.current(0), query.offset(0)), (1, 0));
}
