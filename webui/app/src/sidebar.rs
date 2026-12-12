use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Menu, MenuItem};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{Page, is_leave_allowed, navigate};

/// Resource navigation; account and administration pages live in the profile menu.
#[component]
pub(crate) fn Sidebar(page: Signal<Page>) -> Element {
    let admin = use_auth().is_admin();
    rsx! {
        // RUM names clicks by this literal, never by a link's label.
        aside { class: "sidebar", "data-rum-action": "sidebar",
            Link { class: "brand", to: "/",
                span { class: "brand-mark",
                    Icon { name: "brand", size: 27 }
                }
                "firemage"
            }
            div { class: "workspace-label", "CONTROL PLANE" }
            nav { "aria-label": "Main navigation",
                for item in Page::SIDEBAR.into_iter().filter(|item| item.is_visible_to(admin)) {
                    NavItem { page, item }
                }
            }
            div { class: "sidebar-bottom",
                NavItem { page, item: Page::Host }
            }
        }
    }
}

/// Phone navigation uses the same routes and leave guards as the desktop sidebar.
#[component]
pub(crate) fn MobileNavigation(page: Signal<Page>) -> Element {
    let admin = use_auth().is_admin();
    rsx! {
        div { class: "mobile-navigation",
            Menu { id: "navigation", title: "Navigation", trigger: rsx! { "Menu" },
                for item in Page::SIDEBAR.into_iter().chain([Page::Host]).filter(|item| item.is_visible_to(admin)) {
                    MenuItem { icon: item.slug(), label: item.label(), current: page() == item,
                        onselect: move |_| {
                            if is_leave_allowed(item.slug()) { navigate(item); page.set(item); }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn NavItem(page: Signal<Page>, item: Page) -> Element {
    let current = page() == item;
    rsx! {
        button {
            class: if current { "nav-item active" } else { "nav-item" },
            "aria-current": if current { "page" } else { "false" },
            onclick: move |_| {
                if is_leave_allowed(item.slug()) {
                    navigate(item);
                    page.set(item);
                }
            },
            span { class: "nav-icon",
                Icon { name: item.slug() }
            }
            "{item.label()}"
        }
    }
}
