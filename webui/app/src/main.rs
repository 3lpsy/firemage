//! Desktop browser entry point and authenticated application shell.
mod profile;
mod route;
mod session;
mod sidebar;
use dioxus::prelude::*;
use dioxus::router::{NavigationTarget, RouterConfig};
use firemage_webui_component_controls::{Icon, Notice};
use firemage_webui_provider_api::ApiProvider;
use firemage_webui_provider_auth::{use_auth, use_auth_provider};
use firemage_webui_routes::{Page, VmPath, parse_vm_path, use_page, use_vm_id};

fn main() {
    firemage_webui_logging::init();
    #[cfg(target_arch = "wasm32")]
    dioxus::launch(App);
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[component]
fn App() -> Element {
    firemage_webui_logging::ensure_panic_hook();
    rsx! {
        ApiProvider {
            AppRouter {}
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[component]
fn AppRouter() -> Element {
    let _auth = use_auth_provider();
    rsx! {
        Router::<route::Route> {
            config: || {
                RouterConfig::<route::Route>::default().on_update(|state| {
                    let target = state.current().to_string();
                    firemage_webui_routes::blocked_restore_path(&target)
                        .and_then(|restore| restore.parse().ok())
                        .map(NavigationTarget::Internal)
                })
            },
        }
    }
}

#[component]
pub(crate) fn Shell() -> Element {
    let auth = use_auth();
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
    if !auth.is_logged_in() && !auth.is_suspended() {
        return rsx! {
            firemage_webui_page_login::Login {}
        };
    }
    let session_revision = auth.session_revision();
    // The full-screen Web Shell has no sidebar or page chrome, so it can fill a browser tab.
    if let (Page::Vms, VmPath::Shell { id, session }) = (page(), parse_vm_path(&vm_path())) {
        return rsx! {
            session::SessionBoundary { revision: session_revision,
                firemage_webui_component_web_shell::FullScreenShell { key: "{id}-{session:?}", id, session }
            }
            if auth.is_suspended() {
                firemage_webui_page_login::SignInAgain {}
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
                                firemage_webui_view_vms::Vms {}
                            },
                            Page::Snapshots => rsx! { firemage_webui_view_snapshots::Snapshots {} },
                            Page::Networks => rsx! {
                                firemage_webui_view_networks::Networks {}
                            },
                            Page::Egress => rsx! { firemage_webui_view_egress::EgressCatalog {} },
                            Page::Hardware => rsx! { firemage_webui_view_hardware::Hardware {} },
                            Page::Kernels => rsx! { firemage_webui_view_kernels::Kernels {} },
                            Page::Assets => rsx! { firemage_webui_view_assets::Assets {} },
                            Page::Mounts => rsx! { firemage_webui_view_mounts::Mounts {} },
                            Page::Services => rsx! { firemage_webui_view_services::Services {} },
                            Page::Activity => rsx! {
                                firemage_webui_view_activity::Activity {}
                            },
                            Page::Tokens => rsx! {
                                firemage_webui_view_tokens::Tokens {}
                            },
                            Page::Credentials => rsx! { firemage_webui_view_credentials::Credentials {} },
                            Page::Users => rsx! {
                                firemage_webui_view_users::Users {}
                            },
                            Page::Config => rsx! {
                                firemage_webui_view_config::Config {}
                            },
                            Page::Host => rsx! {
                                firemage_webui_view_host::Host {}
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
        if auth.is_suspended() {
            firemage_webui_page_login::SignInAgain {}
        }
    }
}
