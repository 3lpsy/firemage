use crate::Core;
use firemage_guest_control_protocol::{Request, Response, Status};
use firemage_orm::vms;
use firemage_wire::VmSpec;

/// Connections to a running guest and its managed control agent.
#[async_trait::async_trait]
pub trait Guests: Core {
    /// A vsock stream to `port` on the guest, refused unless the socket's peer is the VM's own
    /// Firecracker process.
    async fn connect_guest(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        port: u32,
    ) -> anyhow::Result<tokio::net::UnixStream>;
    async fn guest_control_status(&self, row: &vms::Model, spec: &VmSpec)
    -> anyhow::Result<Status>;
    async fn guest_control_response(
        &self,
        row: &vms::Model,
        spec: &VmSpec,
        request: &Request,
    ) -> anyhow::Result<Response>;
    /// The boot record of the VM's current process enables managed guest control.
    fn is_managed_control_boot(&self, row: &vms::Model) -> bool;
}
