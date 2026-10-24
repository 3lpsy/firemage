mod ext4_growth;
mod extract;
mod extract_sandbox;
mod image;
pub use ext4_growth::{grow_ext4, is_ext4_growth_required, lock_ext4_resize};
mod oci;
mod oci_init;
mod remote;
mod seed;
mod seed_owner;
mod volume;
pub use extract::*;
pub use firemage_oci::{RegistryCredentials, RegistryOptions};
pub use image::*;
pub use oci_init::OCI_INIT_VERSION;
pub use seed::*;
pub use volume::volume;

pub async fn command(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(600),
        tokio::process::Command::new(program)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await??;
    anyhow::ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

mod guest_files;
pub use guest_files::*;
