/// Tests in other packages find the executable Cargo built for this package's integration tests.
#[test]
fn binary_is_the_executable_cargo_built() {
    let built = std::path::Path::new(env!("CARGO_BIN_EXE_firemage-test-support"));
    assert_eq!(
        firemage_test_support::binary().canonicalize().unwrap(),
        built.canonicalize().unwrap()
    );
}
