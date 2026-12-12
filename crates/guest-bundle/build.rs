use std::{env, fs, path::PathBuf};

#[path = "src/validate.rs"]
mod validation;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::var_os("CARGO_FEATURE_PACKAGED").is_some() {
        return Ok(());
    }
    println!("cargo:rerun-if-env-changed=FIREMAGE_GUEST_BIN_PATH");
    println!("cargo:rerun-if-env-changed=FORGE_CI_INPUT_GUEST_PATH");
    // forge-ci hands the verified guest build to the host build as its GUEST file input.
    let path = env::var_os("FIREMAGE_GUEST_BIN_PATH")
        .or_else(|| env::var_os("FORGE_CI_INPUT_GUEST_PATH"))
        .map(PathBuf::from)
        .ok_or(
            "Build the embedded guest first: use `just cargo-build`, or run \
         `just cargo-guest-build` and set FIREMAGE_GUEST_BIN_PATH to its printed path before \
         invoking Cargo directly",
        )?;
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = fs::read(&path)?;
    validation::validate(&bytes)?;
    let output = PathBuf::from(env::var("OUT_DIR")?);
    fs::write(output.join("firemage-guest"), bytes)?;
    Ok(())
}
