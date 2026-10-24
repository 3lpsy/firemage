use super::{model::encoded_size, state::AssetState};
use dioxus::prelude::*;
use firemage_webui_component_code::Syntax;
use firemage_webui_component_controls::size;
use firemage_wire::{LineEndings, TEXT_ASSET_MAX_BYTES};

/// Syntax choice at the start of the editor's status strip; it only changes highlighting.
#[component]
pub fn StripStart(state: AssetState) -> Element {
    let mut syntax = state.syntax;
    rsx! {
        select { id: "asset-syntax", "aria-label": "Syntax", value: syntax().slug(),
            onchange: move |event| syntax.set(Syntax::from_slug(&event.value())),
            for choice in Syntax::ALL {
                option { value: choice.slug(), selected: choice == syntax(), "{choice.label()}" }
            }
        }
    }
}

/// Line endings the file is saved with, its saved size against the edit cap, and Unsaved.
#[component]
pub fn StripEnd(state: AssetState, dirty: bool) -> Element {
    let mut endings = state.endings;
    let bytes = encoded_size(&state.draft.read(), endings());
    let limit = TEXT_ASSET_MAX_BYTES / (1024 * 1024);
    rsx! {
        select { id: "asset-line-endings", "aria-label": "Line endings",
            onchange: move |event| endings.set(if event.value() == "crlf" { LineEndings::Crlf } else { LineEndings::Lf }),
            option { value: "lf", selected: endings() == LineEndings::Lf, "LF" }
            option { value: "crlf", selected: endings() == LineEndings::Crlf, "CRLF" }
        }
        span { class: if bytes > TEXT_ASSET_MAX_BYTES { "asset-over" } else { "" }, "{size(bytes)} of {limit} MiB" }
        if dirty { span { class: "asset-dirty", "Unsaved" } }
    }
}
