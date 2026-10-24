use super::{SourceForm, auth_model::AuthForm};
use dioxus::prelude::*;
use firemage_webui_component_controls::{ResourceSelect, SecretFieldLabel};

#[derive(Clone, Copy, PartialEq)]
pub enum SecretKind {
    Username,
    Password,
    AccessKey,
    SecretKey,
    SessionToken,
    PrivateKey,
    Passphrase,
}

impl SecretKind {
    fn field(self, auth: &mut AuthForm) -> &mut String {
        match self {
            Self::Username => &mut auth.username_secret,
            Self::Password => &mut auth.password_secret,
            Self::AccessKey => &mut auth.access_key_secret,
            Self::SecretKey => &mut auth.secret_key_secret,
            Self::SessionToken => &mut auth.session_token_secret,
            Self::PrivateKey => &mut auth.private_key_secret,
            Self::Passphrase => &mut auth.passphrase_secret,
        }
    }
}

#[component]
pub fn SecretChoice(
    id: String,
    label: String,
    value: String,
    names: Vec<String>,
    onchange: EventHandler<String>,
    #[props(default)] disabled: bool,
    #[props(default)] optional: bool,
    onrefresh: EventHandler<()>,
) -> Element {
    rsx! { div { class: "field",
        SecretFieldLabel { id: id.clone(), label, onrefresh }
        ResourceSelect { id, value, options: names.into_iter().map(|name| (name.clone(), name)).collect(),
            placeholder: if optional { "None" } else { "Select secret" }, disabled, required: !optional, onchange }
    } }
}

#[component]
pub fn AuthSecret(
    id: String,
    label: String,
    mut form: Signal<SourceForm>,
    kind: SecretKind,
    names: Vec<String>,
    disabled: bool,
    #[props(default)] optional: bool,
    onrefresh: EventHandler<()>,
) -> Element {
    let value = kind.field(&mut form.peek().auth.clone()).clone();
    rsx! { SecretChoice { id, label, value, names, disabled, optional, onrefresh,
        onchange: move |value| *kind.field(&mut form.write().auth) = value }
    }
}
