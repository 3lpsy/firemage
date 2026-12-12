use crate::Hardware;
use firemage_runtime_host::{Core, Egress, Guests, Networks, Vms};
use std::sync::Arc;

/// What the hardware broker needs from the runtime.
pub trait HardwareHost: Core + Vms + Networks + Egress + Guests {
    /// An owned host for work that outlives the caller, such as the reconcile loop.
    fn owned(&self) -> Arc<dyn HardwareHost>;
}
impl<T: Core + Vms + Networks + Egress + Guests + Clone + 'static> HardwareHost for T {
    fn owned(&self) -> Arc<dyn HardwareHost> {
        Arc::new(self.clone())
    }
}

/// Host hardware brokered to VMs: inventory, discovery, grants, usbmuxd, Bluetooth and raw USB
/// sessions, over the runtime's `Hardware` state.
#[derive(Clone, Copy)]
pub struct HardwareBroker<'a> {
    pub(crate) host: &'a dyn HardwareHost,
    pub(crate) hardware: &'a Hardware,
}
impl<'a> HardwareBroker<'a> {
    pub fn new(host: &'a dyn HardwareHost, hardware: &'a Hardware) -> Self {
        Self { host, hardware }
    }
}
