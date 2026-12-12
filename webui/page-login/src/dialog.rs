use crate::form::SignInForm;
use dioxus::prelude::*;
use firemage_webui_provider_auth::use_auth;

/// Sign-in over the pages an expired session left mounted, so their unsaved changes survive.
/// It has no close button: dismissing it would leave pages that every request refuses.
#[component]
pub fn SignInAgain() -> Element {
    let auth = use_auth();
    rsx! {
        div { class: "modal-backdrop",
            div {
                class: "modal",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Session expired",
                header {
                    h2 { "Session expired" }
                }
                div { class: "modal-content",
                    p { class: "muted",
                        "Sign in again to continue. This page and its unsaved changes stay as they were."
                    }
                    SignInForm { username: auth.username(), notice: String::new() }
                    div { class: "actions end",
                        button {
                            r#type: "button",
                            onclick: move |_| auth.discard_suspended(),
                            "Discard changes and sign out"
                        }
                    }
                }
            }
        }
    }
}
