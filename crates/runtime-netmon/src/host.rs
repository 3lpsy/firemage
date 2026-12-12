use crate::Captures;
use firemage_runtime_host::{Core, Egress, Networks, Vms};
use std::sync::Arc;

/// What network monitoring needs from the runtime.
pub trait NetmonHost: Core + Vms + Networks + Egress {
    /// An owned host for work that outlives the caller, such as draining a capture.
    fn owned(&self) -> Arc<dyn NetmonHost>;
}
impl<T: Core + Vms + Networks + Egress + Clone + 'static> NetmonHost for T {
    fn owned(&self) -> Arc<dyn NetmonHost> {
        Arc::new(self.clone())
    }
}

/// Network monitoring of the runtime's VMs: their captures, history and TAP teardown.
#[derive(Clone, Copy)]
pub struct Netmon<'a> {
    pub(crate) host: &'a dyn NetmonHost,
    pub(crate) captures: &'a Captures,
}
impl<'a> Netmon<'a> {
    pub fn new(host: &'a dyn NetmonHost, captures: &'a Captures) -> Self {
        Self { host, captures }
    }
}
