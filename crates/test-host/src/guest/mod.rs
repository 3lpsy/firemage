//! What a guest boots: the pinned kernel, a bring-your-own Alpine root filesystem with the init
//! contract and helper, and the VM definitions that run a script on it.

mod rootfs;
mod spec;

pub use rootfs::{ALPINE, GuestFile, INIT, KERNEL, build_rootfs};
pub use spec::{BOOT_ARGS, definition, merged};
