use super::{SourceForm, auth::AuthFields};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Info, ResourceConnectionField};

#[component]
pub fn SourceFields(
    mut form: Signal<SourceForm>,
    owner: String,
    disabled: bool,
    #[props(default)] editing: bool,
) -> Element {
    rsx! {
        fieldset { disabled,
            div { class: "field",
                div { class: "secret-field-label", label { r#for: "asset-import-url", if form.read().is_git { "Git URL" } else { "Asset HTTPS URL" } }
                    Info { title: if form.read().is_git { "Git URL" } else { "Asset HTTPS URL" },
                        if form.read().is_git { "Import an HTTPS or SSH repository. The server caches a checkout with Git metadata. Credentials remain on the server; later syncing inside the guest needs its own credentials. Git LFS files remain pointers." }
                        else { "The server downloads this HTTPS URL once from a public or allowlisted host and saves the file in your asset library. Attachments can request a fresh download at preparation/start. Add a SHA-256 checksum to verify its contents." }
                    }
                }
                input { id: "asset-import-url", value: form.read().url.clone(), required: true,
                    placeholder: if form.read().is_git { "https://example.com/team/repo.git" } else { "https://example.com/config.toml" },
                    oninput: move |event| form.write().url = event.value() }
                if editing { p { class: "small muted", "Leave the URL unchanged to retain any hidden query parameters." } }
            }
            if form.read().is_git {
                label { class: "field", "Git reference"
                    select { id: "asset-git-reference", value: form.read().reference_kind.clone(), onchange: move |e| form.write().reference_kind = e.value(),
                        option { value: "default_branch", "Default branch" }
                        option { value: "branch", "Branch" }
                        option { value: "tag", "Tag" }
                        option { value: "commit", "Commit pin" }
                    }
                }
                if form.read().reference_kind != "default_branch" {
                    label { class: "field", if form.read().reference_kind == "commit" { "Full commit ID" } else { "Reference name" }
                        input { id: "asset-git-ref-name", required: true, value: form.read().reference_name.clone(), oninput: move |e| form.write().reference_name = e.value() }
                    }
                }
                label { class: "check", input { id: "asset-git-submodules", r#type: "checkbox", checked: form.read().submodules, onchange: move |e| form.write().submodules = e.checked() } "Pull submodules"
                    Info { title: "Pull submodules", "Fetch submodules at their recorded commits. Every remote uses the selected connection and host checks. Credentials are only reused for the same origin; another origin may require separate credentials." }
                }
            } else {
                label { class: "field", "SHA-256 (optional)" input { id: "asset-import-sha", value: form.read().sha256.clone(), oninput: move |e| form.write().sha256 = e.value() } }
            }
            ResourceConnectionField { id: "asset-import-connection", owner, value: Some(form.read().connection.clone()), disabled,
                onchange: move |value| form.write().connection = value }
        }
        AuthFields { form, disabled }
    }
}
