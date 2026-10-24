use dioxus::prelude::*;
use std::ops::Range;

// Must match style.css: 12px text at line-height 1.8 below 11px of padding (the caret band adds
// the textarea's 1px border in CSS).
const LINE_PX: f64 = 21.6;
const PAD_PX: f64 = 11.0;

/// Top of 0-based `line` inside a scrolled editor, in pixels.
fn line_top(line: usize, scroll_top: i32) -> f64 {
    PAD_PX + line as f64 * LINE_PX - f64::from(scroll_top)
}

/// Most line numbers drawn at once, enough for a 5000 px tall editor.
const WINDOW: usize = 240;

/// 0-based lines whose numbers the gutter draws at `scroll_top`, so its cost does not grow with
/// the file.
pub(crate) fn visible_lines(scroll_top: i32, count: usize) -> Range<usize> {
    let first = ((f64::from(scroll_top.max(0)) / LINE_PX) as usize).min(count.saturating_sub(1));
    first..(first + WINDOW).min(count)
}

/// Line numbers for the scrolled window, a lit caret line and marks on changed lines. A hidden
/// copy of the last number keeps the width steady while scrolling.
#[component]
pub(crate) fn Gutter(
    value: Signal<String>,
    scroll: Signal<(i32, i32)>,
    caret: Memo<(usize, usize)>,
    changed: Memo<Vec<Range<usize>>>,
) -> Element {
    let count = use_memo(use_reactive((&value,), |(value,)| {
        value.read().matches('\n').count() + 1
    }));
    let top = scroll().1;
    let lines = visible_lines(top, count());
    let offset = lines.start as f64 * LINE_PX - f64::from(top);
    let numbers: String = lines.map(|line| format!("{}\n", line + 1)).collect();
    rsx! {
        pre { class: "syntax-gutter", "aria-hidden": "true",
            for range in changed() {
                span { class: "syntax-changed",
                    style: "top:{line_top(range.start, top)}px;height:{range.len() as f64 * LINE_PX}px"
                }
            }
            span { class: "syntax-caret-number", style: "top:{line_top(caret().0 - 1, top)}px" }
            span { class: "syntax-gutter-width", "{count}" }
            code { style: "transform:translateY({offset}px)", "{numbers}" }
        }
    }
}

/// Band behind the caret line in the text column.
#[component]
pub(crate) fn CaretLine(caret: Memo<(usize, usize)>, scroll: Signal<(i32, i32)>) -> Element {
    rsx! {
        div { class: "syntax-caret-line", "aria-hidden": "true",
            style: "top:{line_top(caret().0 - 1, scroll().1)}px"
        }
    }
}

/// Strip under the editor: page controls, the caret line and column, then more page controls.
#[component]
pub(crate) fn Status(
    caret: Memo<(usize, usize)>,
    start: Option<Element>,
    end: Option<Element>,
) -> Element {
    let (line, column) = caret();
    rsx! {
        div { class: "syntax-status",
            {start}
            span { class: "syntax-caret", "Ln {line}, Col {column}" }
            {end}
        }
    }
}

/// 1-based line and column of a textarea caret given in UTF-16 code units.
pub(crate) fn line_column(text: &str, utf16_offset: u32) -> (usize, usize) {
    let (mut line, mut column, mut units) = (1, 1, 0);
    for character in text.chars() {
        if units >= utf16_offset as usize {
            break;
        }
        units += character.len_utf16();
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[cfg(test)]
#[path = "tests/chrome_tests.rs"]
mod tests;
