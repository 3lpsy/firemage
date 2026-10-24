use crate::changes::changed_lines;
use crate::chrome::{CaretLine, Gutter, Status, line_column};
use crate::paint::Paint;
use crate::syntax::{PAINT_MAX_BYTES, Syntax};
use dioxus::prelude::*;
use wasm_bindgen::JsCast;

/// Highlighting painted under one native textarea, which keeps editing, selection, undo and
/// find. The paint is never editable or announced and is hidden above `PAINT_MAX_BYTES`.
#[component]
pub fn CodeEditor(
    label: String,
    id: String,
    value: Signal<String>,
    syntax: Syntax,
    #[props(default = 12)] rows: u32,
    #[props(default)] disabled: bool,
    #[props(default = true)] show_label: bool,
    /// Line numbers beside the text, with the caret line lit.
    #[props(default)]
    gutter: bool,
    /// Saved text; the gutter marks lines that differ from it.
    baseline: Option<Memo<String>>,
    /// Strip under the text: `status_start`, the caret line and column, then `status_end`.
    #[props(default)]
    status: bool,
    status_start: Option<Element>,
    status_end: Option<Element>,
    /// Take the parent's remaining height instead of `rows`.
    #[props(default)]
    fill: bool,
) -> Element {
    let scroll = use_signal(|| (0, 0));
    let cursor = use_signal(|| 0);
    let track_cursor = gutter || status;
    let lines = use_memo(use_reactive((&value, &syntax), |(value, syntax)| {
        let source = value.read();
        if source.len() > PAINT_MAX_BYTES {
            Vec::new()
        } else {
            syntax.highlight(&source)
        }
    }));
    let plain = use_memo(use_reactive((&value,), |(value,)| {
        value.read().len() > PAINT_MAX_BYTES
    }));
    let caret = use_memo(use_reactive((&value,), move |(value,)| {
        if track_cursor {
            line_column(&value.read(), cursor())
        } else {
            (1, 1)
        }
    }));
    let changed = use_memo(use_reactive((&value, &baseline), |(value, baseline)| {
        baseline.map_or_else(Vec::new, |baseline| {
            changed_lines(&baseline.read(), &value.read())
        })
    }));
    let editor = rsx! {
        div { class: if plain() { "syntax-editor is-plain" } else { "syntax-editor" },
            if gutter { CaretLine { caret, scroll } }
            Paint { lines, scroll }
            Input { id: id.clone(), label: label.clone(), value, rows, disabled, scroll, cursor, track_cursor }
        }
    };
    let field = rsx! {
        label { class: if fill { "field syntax-fill" } else { "field" }, r#for: "{id}",
            if show_label { span { "{label}" } }
            if gutter {
                div { class: "syntax-frame", Gutter { value, scroll, caret, changed } {editor} }
            } else {
                {editor}
            }
        }
    };
    rsx! {
        style { {include_str!("style.css")} }
        if status {
            div { class: if fill { "syntax-block syntax-fill" } else { "syntax-block" },
                {field}
                Status { caret, start: status_start, end: status_end }
            }
        } else {
            {field}
        }
    }
}

// The textarea alone, so scroll and caret updates do not re-render it.
#[component]
fn Input(
    id: String,
    label: String,
    mut value: Signal<String>,
    rows: u32,
    disabled: bool,
    mut scroll: Signal<(i32, i32)>,
    mut cursor: Signal<u32>,
    track_cursor: bool,
) -> Element {
    let element = move |id: &str| {
        web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id(id))
    };
    let caret = {
        let id = id.clone();
        move || {
            if let Some(input) = element(&id)
                .and_then(|element| element.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
                && let Ok(Some(offset)) = input.selection_start()
            {
                cursor.set(offset);
            }
        }
    };
    let scroll_id = id.clone();
    rsx! {
        textarea {
            class: "code-editor syntax-input", id: "{id}", rows, disabled,
            "aria-label": label,
            spellcheck: "false", "autocorrect": "off", autocapitalize: "off", autocomplete: "off", wrap: "off",
            value: value(),
            oninput: {
                let mut caret = caret.clone();
                move |event: FormEvent| {
                    value.set(event.value());
                    if track_cursor { caret() }
                }
            },
            onkeyup: {
                let mut caret = caret.clone();
                move |_| if track_cursor { caret() }
            },
            onclick: {
                let mut caret = caret.clone();
                move |_| if track_cursor { caret() }
            },
            onscroll: move |_| {
                if let Some(element) = element(&scroll_id) {
                    scroll.set((element.scroll_left(), element.scroll_top()));
                }
            },
        }
    }
}
