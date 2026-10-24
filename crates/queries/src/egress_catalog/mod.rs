mod policies;
mod proxies;
mod references;
mod validation;
pub use policies::*;
pub use proxies::*;
pub(crate) use references::bind_vm_egress;
pub use references::*;
pub use validation::{CatalogInUse, CatalogRevisionConflict};
#[cfg(test)]
#[path = "tests/migration_tests.rs"]
mod migration_tests;
#[cfg(test)]
mod tests;

mod resource_references;
pub(crate) use resource_references::ensure_vm_resource_proxies;
pub use resource_references::{proxy_resource_mounts, proxy_resource_vms};
