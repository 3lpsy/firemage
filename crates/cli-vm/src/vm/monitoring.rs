use firemage_cli_support::backend::Backend;
use firemage_cli_support::{overrides, print, resolve};

pub async fn run(backend: &Backend, id: &str, level: &str) -> anyhow::Result<()> {
    let monitoring = overrides::monitoring(level)?;
    let id = resolve::vm(backend, id).await?;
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
    print(&vm)
}
