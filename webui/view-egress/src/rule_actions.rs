use crate::model::Draft;
use dioxus::prelude::*;
use firemage_webui_component_controls::IconButton;

#[component]
pub(crate) fn RuleActions(
    mut draft: Signal<Draft>,
    index: usize,
    #[props(default)] socks: bool,
) -> Element {
    let protocol = if socks { "SOCKS" } else { "HTTP" };
    let count = if socks {
        draft.read().socks.len()
    } else {
        draft.read().rules.len()
    };
    let number = index + 1;
    rsx! {
        div { class: "actions",
            IconButton { icon: "arrow-up", label: "Move {protocol} rule {number} up", disabled: index == 0,
                onclick: move |_| { let mut draft = draft.write(); let rows = if socks { &mut draft.socks } else { &mut draft.rules }; if index > 0 { rows.swap(index, index - 1); } } }
            IconButton { icon: "arrow-down", label: "Move {protocol} rule {number} down", disabled: index + 1 == count,
                onclick: move |_| { let mut draft = draft.write(); let rows = if socks { &mut draft.socks } else { &mut draft.rules }; if index + 1 < rows.len() { rows.swap(index, index + 1); } } }
            IconButton { icon: "trash", label: "Remove {protocol} rule {number}",
                onclick: move |_| { let mut draft = draft.write(); let rows = if socks { &mut draft.socks } else { &mut draft.rules }; rows.remove(index); } }
        }
    }
}
