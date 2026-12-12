use dioxus::prelude::*;
use firemage_webui_component_controls::*;
use firemage_webui_provider_auth::use_auth;

/// The password and OIDC form both sign-in screens share; `notice` is its first message.
#[component]
pub(crate) fn SignInForm(username: String, notice: String) -> Element {
    let auth = use_auth();
    let username = use_signal(|| username);
    let mut password = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| notice);
    let oidc = auth.session.read()["oidc_enabled"]
        .as_bool()
        .unwrap_or(false);
    rsx! {
        Notice { message: error() }
        form {
            onsubmit: move |e| {
                e.prevent_default();
                if busy() {
                    return;
                }
                busy.set(true);
                error.set(String::new());
                spawn(async move {
                    let result = auth.login(username(), password()).await;
                    password.set(String::new());
                    if let Err(e) = result {
                        error.set(e);
                    }
                    busy.set(false);
                });
            },
            Field {
                label: "Username",
                id: "login-username",
                value: username,
                required: true,
            }
            Field {
                label: "Password",
                id: "login-password",
                value: password,
                kind: "password",
                required: true,
            }
            button {
                class: "primary wide",
                r#type: "submit",
                disabled: busy(),
                if busy() {
                    "Signing in…"
                } else {
                    "Sign in"
                }
            }
        }
        if oidc {
            div { class: "separator", "or" }
            a { class: "button wide", href: "/v1/browser/oidc/start",
                "Continue with OpenID Connect"
            }
        }
    }
}
