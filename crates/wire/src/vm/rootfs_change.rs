use super::{Asset, VmSpec};

impl VmSpec {
    /// True when `next` only raises a managed OCI root disk's `size_mib`.
    pub fn is_rootfs_growth(&self, next: &Self) -> bool {
        if !self.is_managed_oci() || !next.is_managed_oci() {
            return false;
        }
        let (
            Some(Asset::Oci {
                size_mib: before, ..
            }),
            Some(Asset::Oci {
                size_mib: after, ..
            }),
        ) = (&self.rootfs, &next.rootfs)
        else {
            return false;
        };
        let mut expected = self.rootfs.clone();
        if let Some(Asset::Oci { size_mib, .. }) = &mut expected {
            *size_mib = *after;
        }
        after > before && expected == next.rootfs
    }

    /// True when `next` names a different root image, which only a rebuild can apply to an
    /// existing root disk; credential rotation and growth edit it in place.
    pub fn is_rootfs_replaced(&self, next: &Self) -> bool {
        self.rootfs != next.rootfs
            && !self.is_rootfs_auth_edit(next)
            && !self.is_rootfs_growth(next)
    }
}
