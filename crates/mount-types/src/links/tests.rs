use super::*;

fn path(bytes: &[u8]) -> RelativePath {
    RelativePath::new(bytes).unwrap()
}

#[test]
fn absolute_targets_are_portable_without_collapsing_chain_components() {
    let root = LinkRoot::new(b"/host/project").unwrap();
    for (link, target, expected) in [
        (
            b"link".as_slice(),
            b"/host/project/data".as_slice(),
            b"data".as_slice(),
        ),
        (b"dir/link", b"/host/project/data", b"../data"),
        (b"link", b"/host/project", b"."),
        (b"dir/link", b"/host/project/", b".."),
        (
            b"dir/link",
            b"/host/project//hop/../data",
            b"../hop/../data",
        ),
        (b"dir/link", b"./../data", b"./../data"),
        (b"dir/link", b"/host/project/\xff", b"../\xff"),
    ] {
        let normalized = normalize_link_target(&path(link), target, Some(&root)).unwrap();
        assert_eq!(normalized, expected);
        path(link).ensure_safe_link(&normalized).unwrap();
    }
    let root = LinkRoot::new(b"/").unwrap();
    assert_eq!(
        normalize_link_target(&path(b"link"), b"/", Some(&root)).unwrap(),
        b"."
    );
    assert_eq!(
        normalize_link_target(&path(b"dir/link"), b"/file", Some(&root)).unwrap(),
        b"../file"
    );
}

#[test]
fn absolute_targets_need_the_exact_authorized_prefix_and_keep_wire_rejection() {
    let root = LinkRoot::new(b"/tree").unwrap();
    let link = path(b"dir/link");
    for target in [
        b"/tree-other/file".as_slice(),
        b"/alias/file",
        b"/tree/../outside",
        b"/tree/\0file",
    ] {
        assert!(normalize_link_target(&link, target, Some(&root)).is_err());
    }
    assert!(normalize_link_target(&link, b"/tree/file", None).is_err());
    assert!(link.ensure_safe_link(b"/tree/file").is_err());
    for root in [
        b"relative".as_slice(),
        b"/tree/../other",
        b"/tree/./other",
        b"/tree\0",
    ] {
        assert!(LinkRoot::new(root).is_err());
    }
}

#[test]
fn normalization_enforces_input_output_component_and_depth_bounds() {
    let root = LinkRoot::new(b"/r").unwrap();
    let mut parts = vec![vec![b'a'; 255]; 15];
    parts.push(vec![b'b'; 253]);
    let mut target = b"/r/".to_vec();
    target.extend(parts.join(&b'/'));
    assert_eq!(target.len(), 4096);
    assert_eq!(
        normalize_link_target(&path(b"d/link"), &target, Some(&root))
            .unwrap()
            .len(),
        4096
    );
    assert!(normalize_link_target(&path(b"one/two/link"), &target, Some(&root)).is_err());
    target.push(b'x');
    assert!(normalize_link_target(&path(b"link"), &target, Some(&root)).is_err());
    let component = [b"/r/".as_slice(), &vec![b'a'; 256]].concat();
    assert!(normalize_link_target(&path(b"link"), &component, Some(&root)).is_err());
    let target = [b"/r/".as_slice(), &vec![b"d".to_vec(); 129].join(&b'/')].concat();
    assert!(normalize_link_target(&path(b"link"), &target, Some(&root)).is_err());
}

#[test]
fn absolute_normalization_preserves_intermediate_symlink_escape_detection() {
    let root = LinkRoot::new(b"/tree").unwrap();
    let link = path(b"link");
    let target = normalize_link_target(&link, b"/tree/deep/hop/../outside", Some(&root)).unwrap();
    assert_eq!(target, b"deep/hop/../outside");
    let error = ensure_link_chain(&link, &target, |component| {
        Ok((component.as_bytes() == b"deep/hop").then(|| b"..".to_vec()))
    })
    .unwrap_err();
    assert!(error.contains("points outside this mount"));
}
