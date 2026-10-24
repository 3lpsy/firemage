use crate::Server;
use std::path::Path;

impl Server {
    /// Settings that keep a `direct` data directory self-contained: the kernel and asset
    /// directories are the only defaults that otherwise point outside `dir`.
    pub fn direct_defaults(dir: &Path) -> Self {
        Self::default().pinned_to(dir)
    }

    /// These settings for the direct data directory `dir`: its data, kernel and asset
    /// directories always derive from `dir`, so a moved directory keeps working.
    pub fn pinned_to(self, dir: &Path) -> Self {
        Self {
            data_dir: Some(dir.to_path_buf()),
            kernel_dir: Some(dir.join("kernels")),
            asset_dir: Some(dir.join("assets/files")),
            ..self
        }
    }
}
