use crate::Runtime;
use firemage_runtime_hardware::OwnerAuthority;

impl Runtime {
    pub(crate) fn resource_owner_authority(&self) -> anyhow::Result<OwnerAuthority> {
        self.hardware()
            .resource_owner_authority(self.local_resource_actor.as_ref())
    }
}
