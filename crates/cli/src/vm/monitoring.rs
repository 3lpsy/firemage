use crate::backend::Backend;

pub async fn run(backend: &Backend, id: &str, level: &str) -> anyhow::Result<()> {
    let monitoring = crate::overrides::monitoring(level)?;
    let id = crate::resolve::vm(backend, id).await?;
    let vm = match backend {
        Backend::Remote(client) => client.set_vm_monitoring(&id, &monitoring).await?,
        Backend::Direct(direct) => {
            let vm = direct
                .runtime()
                .update_monitoring(&direct.owner, &id, monitoring)
                .await?;
            direct.record("vm.update", &id).await?;
            vm
        }
    };
    crate::print(&vm)
}
