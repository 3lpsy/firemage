use dioxus::prelude::*;

/// Key a fragment child so account changes drop every page scope and its tasks.
#[component]
pub(crate) fn SessionBoundary(revision: u64, children: Element) -> Element {
    rsx! {
        for revision in [revision] {
            Fragment { key: "{revision}", children: children.clone() }
        }
    }
}

#[cfg(test)]
#[path = "tests/session_tests.rs"]
mod tests;
