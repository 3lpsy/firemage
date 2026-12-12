use crate::Target;
use dioxus::prelude::*;
use firemage_webui_provider_api::{encode, get};
use firemage_wire::ShellSession;
use serde::de::DeserializeOwned;

/// A JSON list under the VM's shell routes, fetched again whenever `refresh` changes.
pub fn use_shell_list<T: DeserializeOwned + Clone + 'static>(
    id: &str,
    route: &str,
    refresh: Signal<u32>,
) -> Resource<Result<Vec<T>, String>> {
    let path = format!("/v1/vms/{}/shell/{route}", encode(id));
    use_resource(move || {
        let _ = refresh();
        let path = path.clone();
        async move {
            let value = get(&path).await?;
            serde_json::from_value::<Vec<T>>(value).map_err(|error| error.to_string())
        }
    })
}

/// Lists again every 2 s while the guest list failed or a selected `main` has not registered.
pub fn use_retry(
    listing: Resource<Result<Vec<ShellSession>, String>>,
    selected: Signal<Target>,
    mut refresh: Signal<u32>,
) {
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(2000).await;
            if listing.pending() {
                continue;
            }
            let retry = match listing.peek().as_ref() {
                Some(Ok(sessions)) => {
                    *selected.peek() == Target::Main
                        && !sessions.iter().any(|session| session.name == "main")
                }
                _ => true,
            };
            if retry {
                refresh += 1;
            }
        }
    });
}
