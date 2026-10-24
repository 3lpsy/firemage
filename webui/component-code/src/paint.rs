use crate::syntax::{Class, Line};
use dioxus::prelude::*;

/// The painted layer of an editor, translated to follow the textarea's scroll offsets.
#[component]
pub(crate) fn Paint(lines: Memo<Vec<Line>>, scroll: Signal<(i32, i32)>) -> Element {
    let (left, top) = scroll();
    rsx! {
        pre { class: "syntax-paint", "aria-hidden": "true",
            code { style: "transform:translate({-left}px, {-top}px)", PaintLines { lines } }
        }
    }
}

#[component]
fn PaintLines(lines: Memo<Vec<Line>>) -> Element {
    rsx! {
        for (index, line) in lines.read().iter().enumerate() {
            PaintLine { key: "{index}", line: line.clone() }
        }
    }
}

/// One line and its newline; unchanged lines keep their nodes between edits.
#[component]
pub(crate) fn PaintLine(line: Line) -> Element {
    rsx! {
        for (text, class) in line.tokens() {
            if class == Class::Plain {
                "{text}"
            } else {
                span { class: class.css(), "{text}" }
            }
        }
        "\n"
    }
}
