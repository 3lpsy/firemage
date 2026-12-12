use firemage_runtime_host::{Core, Resources, Vms};
use std::sync::Arc;

/// What the file asset catalog needs from the runtime.
pub trait FileAssetsHost: Core + Vms + Resources {
    /// An owned host for work that outlives the caller, such as a publication.
    fn owned(&self) -> Arc<dyn FileAssetsHost>;
}
impl<T: Core + Vms + Resources + Clone + 'static> FileAssetsHost for T {
    fn owned(&self) -> Arc<dyn FileAssetsHost> {
        Arc::new(self.clone())
    }
}

/// The owner-scoped file asset catalog: uploads, imports, refreshes and VM attachments.
#[derive(Clone, Copy)]
pub struct FileAssets<'a> {
    pub(crate) host: &'a dyn FileAssetsHost,
}
impl<'a> FileAssets<'a> {
    pub fn new(host: &'a dyn FileAssetsHost) -> Self {
        Self { host }
    }
}
