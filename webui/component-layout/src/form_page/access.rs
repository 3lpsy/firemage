use dioxus::prelude::*;
use firemage_webui_component_controls::Notice;

/// Replaces an administrator-only create or edit page for members, with a link back.
#[component]
pub fn AccessRequired(resource: String, href: String, page: String) -> Element {
    rsx! {
        Notice { message: format!("Administrator access is required to create or edit {resource}.") }
        Link { to: href, "Back to {page}" }
    }
}
