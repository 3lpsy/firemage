use super::{model::short_sha, state::AssetState};
use dioxus::prelude::*;

/// Shown after a save ran into a newer version. Both actions ask first: Reload takes that
/// version and drops the draft, Overwrite saves the draft over it.
#[component]
pub fn ConflictNotice(
    state: AssetState,
    onreload: EventHandler<()>,
    onoverwrite: EventHandler<()>,
) -> Element {
    let Some(latest) = (state.conflict)() else {
        return rsx! {};
    };
    let base = state.asset().map(|asset| asset.sha256).unwrap_or_default();
    let busy = (state.busy)();
    rsx! {
        div { class: "notice asset-conflict", role: "alert",
            span { "This asset changed since you opened it. Your draft is kept." }
            span { class: "mono", "{short_sha(&base)} → {short_sha(&latest.asset.sha256)}" }
            div { class: "actions",
                button { r#type: "button", disabled: busy, onclick: move |_| onreload.call(()), "Reload" }
                button { r#type: "button", class: "danger", disabled: busy, onclick: move |_| onoverwrite.call(()), "Overwrite" }
            }
        }
    }
}
