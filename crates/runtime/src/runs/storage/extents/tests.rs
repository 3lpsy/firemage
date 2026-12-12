use super::{Extent, LAST, SHARED, UNWRITTEN, scan};

#[test]
fn sharing_spans_batches_and_unwritten_allocation_is_counted() {
    let mut calls = 0;
    let shared = scan(4 * 4096, |map| {
        calls += 1;
        assert_eq!(map.flags, 0, "history reads must not sync active disks");
        map.mapped = 2;
        let flags = if calls == 1 {
            [SHARED, 0]
        } else {
            [SHARED | UNWRITTEN, LAST]
        };
        for (index, flags) in flags.into_iter().enumerate() {
            map.extents[index] = Extent {
                logical: map.start + index as u64 * 4096,
                length: 4096,
                flags,
                ..Default::default()
            };
        }
        true
    });
    assert_eq!(calls, 2);
    assert_eq!(shared, Some(8192));
}

#[test]
fn unsupported_or_uncertain_mappings_never_become_zero_shared() {
    assert_eq!(scan(4096, |_| false), None);
    for flags in [0x2, 0x4, 0x8, 0x80, 0x100, 0x200, 0x400, 0x1000, 0x80000000] {
        assert_eq!(
            scan(4096, |map| {
                map.mapped = 1;
                map.extents[0] = Extent {
                    length: 4096,
                    flags: LAST | flags,
                    ..Default::default()
                };
                true
            }),
            None
        );
    }
    assert_eq!(
        scan(0, |map| {
            map.mapped = 1;
            map.extents[0] = Extent {
                length: 4096,
                flags: LAST | SHARED,
                ..Default::default()
            };
            true
        }),
        None,
        "racing allocation cannot underflow used space"
    );
}

#[test]
fn fragmentation_work_is_bounded() {
    let mut calls = 0;
    assert_eq!(
        scan(u64::MAX, |map| {
            calls += 1;
            map.mapped = 1;
            map.extents[0] = Extent {
                logical: map.start,
                length: 4096,
                ..Default::default()
            };
            true
        }),
        None
    );
    assert_eq!(calls, 64);
}
