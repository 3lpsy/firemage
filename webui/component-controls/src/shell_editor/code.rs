use super::tokens::highlight;
use dioxus::prelude::*;

#[component]
pub fn ShellCode(source: String, id: String) -> Element {
    let tokens = highlight(&source);
    rsx! {
        style { {include_str!("style.css")} }
        pre { class: "console shell-code shell-syntax", id,
            code { for token in tokens { span { class: token.class, "{token.text}" } } }
        }
    }
}
