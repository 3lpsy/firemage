//! Host preparation in a disposable machine: tools, KVM, the pinned Firecracker release, a free
//! identity range, and the guest kernel and root filesystem every session shares.

mod fetch;
mod firecracker;
mod identity;
mod prepared;
mod tools;

pub use fetch::{Pinned, fetch_pinned, sha256_file};
pub use firecracker::{FIRECRACKER, Vmm};
pub use identity::{IdRange, occupied_ranges};
pub use prepared::{Host, HostInputs, SessionSlot};
pub use tools::{ensure_kvm, ensure_tools};
