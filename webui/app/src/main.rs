//! Desktop browser entry point and authenticated application shell.
mod profile;
mod session;
mod sidebar;
use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_auth::use_auth_provider;
use firemage_webui_routes::{Page, VmPath, parse_vm_path, use_page, use_vm_id};
fn main() {
    #[cfg(target_arch = "wasm32")]
    dioxus::launch(App);
}
#[component]
fn App() -> Element {
    let auth = use_auth_provider();
    let mut page = use_page();
    let vm_path = use_vm_id();
    let mut error = use_signal(String::new);
    use_effect(move || {
        let _ = auth.session_revision();
        error.set(String::new());
    });
    use_effect(move || {
        if auth.is_logged_in() && !page().is_visible_to(auth.is_admin()) {
            page.set(Page::Vms);
        }
    });
    if !*auth.ready.read() {
        return rsx! {
            div { class: "loading-screen",
                span { class: "brand-mark",
                    Icon { name: "brand", size: 27 }
                }
                p { "Connecting to Firemage…" }
            }
        };
    }
    if !auth.error.read().is_empty() {
        return rsx! {
            div { class: "loading-screen",
                h1 { "Unable to connect" }
                Notice { message: auth.error.read().clone() }
                a { class: "button", href: "/", "Retry" }
            }
        };
    }
    if !auth.is_logged_in() {
        return rsx! {
            firemage_webui_page_login::Login {}
        };
    }
    let session_revision = auth.session_revision();
    // The full-screen Web Shell has no sidebar or page chrome, so it can fill a browser tab.
    if let (Page::Vms, VmPath::Shell { id, session }) = (page(), parse_vm_path(&vm_path())) {
        return rsx! {
            session::SessionBoundary { revision: session_revision,
                firemage_webui_view_web_shell::FullScreenShell { key: "{id}-{session:?}", id, session }
            }
        };
    }
    rsx! {
        session::SessionBoundary { revision: session_revision,
            div { class: "app-shell",
                sidebar::Sidebar { page }
                div { class: "main-shell",
                    header { class: "topbar",
                        sidebar::MobileNavigation { page }
                        div { class: "breadcrumb",
                            "Workspace"
                            span { "/" }
                            strong { "{page().label()}" }
                        }
                        profile::ProfileMenu { page, error }
                    }
                    main {
                        Notice { message: error() }
                        match if page().is_visible_to(auth.is_admin()) { page() } else { Page::Vms } {
                            Page::Vms => rsx! {
                                firemage_webui_page_vms::Vms {}
                            },
                            Page::Snapshots => rsx! { firemage_webui_page_snapshots::Snapshots {} },
                            Page::Networks => rsx! {
                                firemage_webui_page_networks::Networks {}
                            },
                            Page::Egress => rsx! { firemage_webui_view_egress::EgressCatalog {} },
                            Page::Hardware => rsx! { firemage_webui_page_hardware::Hardware {} },
                            Page::Kernels => rsx! { firemage_webui_page_kernels::Kernels {} },
                            Page::Assets => rsx! { firemage_webui_page_assets::Assets {} },
                            Page::Mounts => rsx! { firemage_webui_page_mounts::Mounts {} },
                            Page::Services => rsx! { firemage_webui_page_services::Services {} },
                            Page::Activity => rsx! {
                                firemage_webui_page_activity::Activity {}
                            },
                            Page::Tokens => rsx! {
                                firemage_webui_page_tokens::Tokens {}
                            },
                            Page::Credentials => rsx! { firemage_webui_page_credentials::Credentials {} },
                            Page::Users => rsx! {
                                firemage_webui_page_users::Users {}
                            },
                            Page::Config => rsx! {
                                firemage_webui_page_config::Config {}
                            },
                            Page::Host => rsx! {
                                firemage_webui_page_host::Host {}
                            },
                        }
                    }
                    footer {
                        span { "FIREMAGE" }
                        span { {concat!("v", env!("CARGO_PKG_VERSION"))} }
                    }
                }
            }
        }
    }
}
