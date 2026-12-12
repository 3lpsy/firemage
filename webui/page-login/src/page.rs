use crate::form::SignInForm;
use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_auth::use_auth;

/// The full sign-in screen shown when no pages are mounted.
#[component]
pub fn Login() -> Element {
    let auth = use_auth();
    let notice = if auth.session.read()["session_expired"] == true {
        "Your session expired or was revoked. Sign in again to continue.".to_owned()
    } else if firemage_webui_provider_auth::is_oidc_failure() {
        "OpenID Connect sign-in did not complete. Please try again or use your local account."
            .to_owned()
    } else {
        String::new()
    };
    rsx! {
        div { class: "login-layout",
            section { class: "login-brand",
                div { class: "brand-symbol",
                    Icon { name: "brand", size: 48 }
                }
                h1 { "Your machines.\nYour control." }
                p { "A clear view of every microVM, from first boot to final output." }
                div { class: "login-decoration",
                    div {}
                    div {}
                    div {}
                }
            }
            section { class: "login-panel",
                div { class: "eyebrow", "FIREMAGE / CONTROL PLANE" }
                h2 { "Welcome back" }
                p { class: "muted", "Sign in to manage this host." }
                SignInForm { username: String::new(), notice }
                p { class: "login-note", "Access is managed by your administrator." }
            }
        }
    }
}
