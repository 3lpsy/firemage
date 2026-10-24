use dioxus::prelude::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/terminal_interaction.js")]
extern "C" {
    #[wasm_bindgen(js_name = terminalInteractionBinder)]
    pub fn terminal_interaction_binder() -> JsValue;
    #[wasm_bindgen(js_name = terminalKey)]
    fn terminal_key(id: &str, key: &str);
}

/// Touch keys send input through the mounted terminal's existing connection.
#[component]
pub fn TerminalKeys(container: String) -> Element {
    rsx! {
        div { class: "terminal-keys", role: "group", "aria-label": "Terminal keys",
            for (key, label) in [("Ctrl", "Ctrl"), ("Alt", "Alt"), ("Esc", "Esc"), ("Tab", "Tab"), ("Left", "←"), ("Down", "↓"), ("Up", "↑"), ("Right", "→")] {
                button { r#type: "button", "aria-label": "Terminal {key}",
                    "data-terminal": container.clone(),
                    "data-terminal-modifier": if matches!(key, "Ctrl" | "Alt") { Some(key) } else { None },
                    "aria-pressed": if matches!(key, "Ctrl" | "Alt") { Some("false") } else { None },
                    onpointerdown: move |event| event.prevent_default(),
                    onclick: { let container = container.clone(); move |_| terminal_key(&container, key) },
                    "{label}"
                }
            }
        }
    }
}
