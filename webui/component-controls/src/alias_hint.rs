use dioxus::prelude::*;

/// Default hint under a name or alias input.
pub const ALIAS_HINT: &str = "Letters, digits and dashes.";

/// Under a name or alias input: the rule hint, or why the typed value breaks it. `previous`
/// is the stored name an edit may keep; an empty `hint` shows errors only. Forms still
/// re-check on submit.
#[component]
pub fn AliasHint(
    kind: String,
    value: String,
    #[props(default)] previous: Option<String>,
    #[props(default = ALIAS_HINT.into())] hint: String,
) -> Element {
    let error = (!value.is_empty())
        .then(|| firemage_wire::ensure_alias_change(&kind, &value, previous.as_deref()).err())
        .flatten();
    rsx! {
        if let Some(error) = error {
            p { class: "notice error", role: "alert", "{error}" }
        } else if !hint.is_empty() {
            p { class: "small muted", "{hint}" }
        }
    }
}
