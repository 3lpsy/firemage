use dioxus::prelude::*;
use firemage_webui_component_controls::{Icon, Menu, MenuItem};
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{Page, is_leave_allowed, navigate};

/// Top bar account menu: the signed-in user, their account and administration pages, and Sign out.
#[component]
pub(crate) fn ProfileMenu(page: Signal<Page>, error: Signal<String>) -> Element {
    let auth = use_auth();
    let admin = auth.is_admin();
    let username = auth.username();
    let initial = username
        .chars()
        .next()
        .map_or_else(|| "?".into(), |first| first.to_uppercase().to_string());
    let role = if admin { "Administrator" } else { "Member" };
    rsx! {
        Menu {
            id: "profile",
            title: "{username}",
            active: page().is_profile(),
            trigger: rsx! {
                span { class: "avatar", "aria-hidden": "true", "{initial}" }
                span { class: "profile-name", "{username}" }
                Icon { name: "chevron-down", size: 12 }
            },
            header: rsx! {
                div { class: "menu-header",
                    span { class: "avatar", "aria-hidden": "true", "{initial}" }
                    div {
                        strong { "{username}" }
                        small { "{role}" }
                    }
                }
            },
            for item in Page::PROFILE.into_iter().filter(|item| item.is_visible_to(admin)) {
                MenuItem {
                    icon: item.slug(),
                    label: item.label(),
                    current: page() == item,
                    onselect: move |_| {
                        if is_leave_allowed(item.slug()) {
                            navigate(item);
                            page.set(item);
                        }
                    },
                }
            }
            hr { class: "menu-separator" }
            MenuItem {
                icon: "logout",
                label: "Sign out",
                onselect: move |_| {
                    let revision = auth.session_revision();
                    spawn(async move {
                        if let Err(e) = auth.logout().await
                            && auth.session_revision() == revision
                        {
                            error.set(e);
                        }
                    });
                },
            }
        }
    }
}
