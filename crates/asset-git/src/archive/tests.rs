use super::ensure_confined;
use std::path::Path;

#[test]
fn symlinks_may_dangle_inside_the_checkout_but_never_step_outside_it() {
    let directory = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(directory.path()).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("file"), b"content").unwrap();
    std::os::unix::fs::symlink(".", root.join("here")).unwrap();
    let link = root.join("sub").join("link");
    for target in [
        "../file",
        "../generated/output",
        "missing/../../file",
        "../here/sub",
    ] {
        ensure_confined(&root, &link, Path::new(target)).unwrap();
    }
    // `here` resolves to the root, so its `..` leaves the checkout although it reads as inside.
    for target in ["../..", "../here/..", "missing/../../..", "../../sibling"] {
        assert!(
            ensure_confined(&root, &link, Path::new(target)).is_err(),
            "{target}"
        );
    }
}
