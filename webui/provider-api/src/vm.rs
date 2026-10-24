use dioxus::prelude::*;
use serde_json::Value;

/// Freeze the edited spec and revision while following lifecycle changes from the parent.
pub fn use_vm_edit_source(vm: &Value) -> Value {
    let mut source = use_signal(|| vm.clone()).read().clone();
    if source.is_object() {
        source["state"] = vm["state"].clone();
    }
    source
}

/// Keep the revision from the same response as the edited spec.
pub async fn update_vm(vm: &Value, spec: Value, csrf: &str) -> Result<Value, String> {
    let id = super::encode(&super::text(vm, "id"));
    super::request_if_match(
        "PUT",
        &format!("/v1/vms/{id}"),
        Some(spec),
        csrf,
        vm["spec_revision"].as_str(),
    )
    .await
}

pub fn use_vm_updates(vm: &Value) -> Resource<Result<Value, String>> {
    use_resource(use_reactive(
        (&vm["id"], &vm["state"], &vm["spec_revision"]),
        |(id, _, _)| {
            let path = id
                .as_str()
                .map(|id| format!("/v1/vms/{}/update-status", super::encode(id)));
            async move {
                match path {
                    Some(path) => super::get(&path).await,
                    None => Ok(Value::Null),
                }
            }
        },
    ))
}
