use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=FIREMAGE_HARDWARE_FIXTURE_BUNDLE");
    let source = match std::env::var_os("FIREMAGE_HARDWARE_FIXTURE_BUNDLE") {
        Some(path) => {
            let path = std::fs::canonicalize(path).expect("hardware fixture bundle must exist");
            let size = std::fs::metadata(&path)
                .expect("hardware bundle metadata")
                .len();
            assert!(
                size > 0 && size <= 256 * 1024 * 1024,
                "invalid hardware fixture bundle size"
            );
            println!("cargo:rerun-if-changed={}", path.display());
            format!(
                "pub(crate) const HARDWARE_BUNDLE: Option<&[u8]> = Some(include_bytes!({:?}));\n",
                path
            )
        }
        None => "pub(crate) const HARDWARE_BUNDLE: Option<&[u8]> = None;\n".into(),
    };
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    std::fs::write(output.join("hardware_bundle.rs"), source).expect("hardware fixture binding");
}
