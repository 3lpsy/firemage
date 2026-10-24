use crate::paint::PaintLine;
use crate::syntax::{PAINT_MAX_BYTES, Syntax};
use dioxus::prelude::*;

/// Read-only highlighted text in a console block; `class` adds page classes.
#[component]
pub fn CodeView(
    id: String,
    source: String,
    syntax: Syntax,
    #[props(default)] class: String,
) -> Element {
    let syntax = if source.len() > PAINT_MAX_BYTES {
        Syntax::Plain
    } else {
        syntax
    };
    let lines = syntax.highlight(source.strip_suffix('\n').unwrap_or(&source));
    rsx! {
        style { {include_str!("style.css")} }
        pre { class: "console syntax-view {class}", id,
            code { for line in lines { PaintLine { line } } }
        }
    }
}
