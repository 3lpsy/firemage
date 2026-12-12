use crate::{
    api,
    filter_row::FilterRow,
    filters::LogFilters,
    format::plain_line,
    line::LogLine,
    lines::LogLines,
    summary::SummaryLine,
    tail::{LiveTail, TailEvent},
};
use dioxus::prelude::*;
use firemage_webui_component_controls::{Confirm, Notice};
use firemage_webui_component_log_view::{Follow, LogFrame};
use firemage_webui_provider_api::text;
use firemage_webui_provider_auth::use_auth;
use firemage_webui_routes::{replace_route_query, route_path, route_query};
use firemage_wire_vm_log::VmLogOrder;
use serde_json::Value;
use std::collections::BTreeSet;

/// Typing settles for this long before the server applies the filters.
const DEBOUNCE_MS: u32 = 300;
/// Counts read the whole log, so while lines arrive they refresh at most this often.
const SUMMARY_REFRESH_MS: u32 = 30_000;

/// The VM Logs sub tab. `run` is a Job's current run, named in the summary line.
#[component]
pub fn VmLogs(vm: Value, #[props(default)] run: Option<Value>) -> Element {
    let auth = use_auth();
    let id = text(&vm, "id");
    let name = text(&vm, "name");
    let filters = use_signal(|| LogFilters::from_query(&route_query()));
    let mut applied = use_signal(|| filters.peek().clone());
    use_effect(move || {
        let next = filters();
        spawn(async move {
            gloo_timers::future::TimeoutFuture::new(DEBOUNCE_MS).await;
            if *filters.peek() == next && *applied.peek() != next {
                applied.set(next);
            }
        });
    });
    // Only the full page owns the query string; the inventory's side panel leaves it alone.
    let owner = format!("vms/{id}/");
    use_effect(move || {
        let query = applied().hash_query();
        let path = route_path();
        if path.starts_with(&owner) && path.ends_with("/logs") {
            replace_route_query(&query);
        }
    });

    let mut lines = use_signal(LogLines::default);
    let mut open = use_signal(BTreeSet::<u64>::new);
    let mut follow = use_signal(Follow::default);
    let mut error = use_signal(|| None::<String>);
    let mut reload = use_signal(|| 0u32);
    // `Some(cursor)` once a read has landed; each read starts a fresh tail after its cursor.
    let mut tail_after = use_signal(|| None::<Option<u64>>);
    let mut generation = use_signal(|| 0u64);
    let load_id = id.clone();
    let _load = use_resource(move || {
        let filters = applied();
        let _ = reload();
        let id = load_id.clone();
        async move {
            match api::page(&id, &filters, None).await {
                Ok(page) => {
                    let fresh = LogLines::from_page(page);
                    tail_after.set(Some(fresh.last_seq()));
                    lines.set(fresh);
                    open.write().clear();
                    error.set(None);
                    generation += 1;
                }
                Err(message) => {
                    tail_after.set(None);
                    error.set(Some(message));
                }
            }
        }
    });

    let mut summary_tick = use_signal(|| 0u32);
    let mut summary_stale = use_signal(|| false);
    let totals_id = id.clone();
    let totals = use_resource(move || {
        let (_, _) = (summary_tick(), reload());
        let id = totals_id.clone();
        async move { api::summary(&id, None).await.ok() }
    });
    let matching_id = id.clone();
    let matching = use_resource(move || {
        let (filters, _, _) = (applied(), summary_tick(), reload());
        let id = matching_id.clone();
        async move { api::summary(&id, Some(&filters)).await.ok() }
    });
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(SUMMARY_REFRESH_MS).await;
            if *summary_stale.peek() {
                summary_stale.set(false);
                summary_tick += 1;
            }
        }
    });
    let on_tail = move |event: TailEvent| match event {
        TailEvent::Record(record) => {
            if lines.write().append(*record) {
                follow.write().on_arrivals(1);
                summary_stale.set(true);
            }
        }
        TailEvent::Cleared => {
            lines.write().clear();
            open.write().clear();
            summary_tick += 1;
        }
        TailEvent::Deleted => {}
        TailEvent::Reset => reload += 1,
    };

    let older_id = id.clone();
    let load_older = move |_| {
        let (id, filters, before) = (
            older_id.clone(),
            applied.peek().clone(),
            lines.peek().older(),
        );
        spawn(async move {
            match api::page(&id, &filters, before).await {
                Ok(page) => lines.write().prepend_older(page),
                Err(message) => error.set(Some(message)),
            }
        });
    };
    let mut confirming = use_signal(|| false);
    let clear_id = id.clone();
    let csrf = auth.csrf();
    let clear = move |_| {
        let (id, csrf) = (clear_id.clone(), csrf.clone());
        spawn(async move {
            match api::clear(&id, &csrf).await {
                // The tail may already show the clear's own record, so refetch rather than blank.
                Ok(()) => reload += 1,
                Err(message) => error.set(Some(message)),
            }
            confirming.set(false);
        });
    };

    let current = applied();
    let order = current.order;
    let copy_text = use_memo(move || {
        let order = applied.read().order;
        let lines = lines.read();
        lines
            .ordered(order)
            .into_iter()
            .map(plain_line)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let totals = totals.read().clone().flatten();
    let matching = matching.read().clone().flatten();
    let shown = lines.read();
    let revision = shown.last_seq().unwrap_or_default() ^ ((shown.len() as u64) << 40);
    let footer = match (&matching, &totals) {
        (Some(matching), Some(totals)) => format!("{} of {} lines", matching.total, totals.total),
        _ => format!("{} lines", shown.len()),
    };
    let has_older = shown.older().is_some();
    let all_lines = totals.as_ref().map_or(shown.len() as u64, |t| t.total);
    rsx! {
        style { {include_str!("style.css")} }
        SummaryLine { totals: totals.clone(), run, copy_text: copy_text(),
            export_href: api::export_url(&id, &current), filename: format!("vm-log-{id}.jsonl"),
            can_clear: auth.is_admin(), onclear: move |_| confirming.set(true) }
        FilterRow { filters, counts: matching.clone() }
        if let Some(message) = error() { Notice { message } }
        LogFrame { id: "vm-log-{id}", edge: current.edge(), follow, revision, count: footer,
            if has_older && order == VmLogOrder::Asc {
                button { class: "link vm-log-older", r#type: "button", onclick: load_older.clone(), "Load older lines" }
            }
            if shown.is_empty() {
                p { class: "vm-log-empty", if tail_after().is_some() { "No lines match." } else { "Loading lines…" } }
            }
            for record in shown.ordered(order) {
                LogLine { key: "{record.seq}", record: record.clone(), needle: current.q.clone(),
                    open: open.read().contains(&record.seq),
                    ontoggle: {
                        let seq = record.seq;
                        move |_| { let mut open = open.write(); if !open.remove(&seq) { open.insert(seq); } }
                    }
                }
            }
            if has_older && order == VmLogOrder::Desc {
                button { class: "link vm-log-older", r#type: "button", onclick: load_older, "Load older lines" }
            }
        }
        if let Some(after) = tail_after() {
            LiveTail { key: "{generation}", url: api::stream_url(&id, &current, after), onevent: on_tail }
        }
        if confirming() {
            Confirm { title: "Clear VM logs?", label: "Clear logs",
                description: format!("Deletes all {all_lines} VM log lines for {name}, every source and level. Serial output is kept. This cannot be undone."),
                onconfirm: clear, onclose: move |_| confirming.set(false) }
        }
    }
}
