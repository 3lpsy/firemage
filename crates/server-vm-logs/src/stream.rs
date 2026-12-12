use crate::access::{blocking, visible_vm};
use axum::{
    extract::{Path, Query, State},
    response::sse::{Event, KeepAlive, Sse},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_vm_log::VmLogNotice;
use firemage_wire_vm_log::{VM_LOG_MAX_LIMIT, VmId, VmLogFilter, VmLogOrder, VmLogQuery};
use futures_util::Stream;
use std::{collections::VecDeque, convert::Infallible};
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// Server-sent events of new matching records after the `after` cursor, oldest first:
/// `record` (id = seq), `cleared`, `deleted` (ends the stream) and `reset` (the tail fell
/// behind; re-query, then reconnect from the last cursor).
pub async fn stream(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
    Query(query): Query<VmLogQuery>,
) -> Result<Sse<impl Stream<Item = std::result::Result<Event, Infallible>>>> {
    let mut filter = query.validate()?;
    filter.order = VmLogOrder::Asc;
    filter.before = None;
    filter.limit = VM_LOG_MAX_LIMIT;
    let vm = visible_vm(&runtime, &identity, &id).await?;
    // Subscribing before the backlog read means no record falls between the two.
    let notices = runtime.vm_logs().subscribe();
    let page = {
        let (logs, vm, filter) = (runtime.vm_logs().clone(), vm.clone(), filter.clone());
        blocking(move || logs.query(&vm, &filter)).await?
    };
    let mut pending: VecDeque<Event> = page.records.iter().map(record_event).collect();
    let cursor = page
        .records
        .last()
        .map(|record| record.seq)
        .or(filter.after);
    if page.next.is_some() {
        pending.push_back(Event::default().event("reset"));
    }
    let tail = Tail {
        vm,
        filter,
        cursor,
        notices,
        pending,
        is_done: page.next.is_some(),
    };
    let events = futures_util::stream::unfold(tail, |mut tail| async move {
        let event = tail.next().await?;
        Some((Ok(event), tail))
    });
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

struct Tail {
    vm: VmId,
    filter: VmLogFilter,
    cursor: Option<u64>,
    notices: Receiver<VmLogNotice>,
    pending: VecDeque<Event>,
    is_done: bool,
}

impl Tail {
    async fn next(&mut self) -> Option<Event> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(event);
            }
            if self.is_done {
                return None;
            }
            match self.notices.recv().await {
                Ok(notice) if *notice.vm() != self.vm => {}
                Ok(VmLogNotice::Record(_, record)) => {
                    if self.cursor.is_none_or(|cursor| record.seq > cursor)
                        && self.filter.is_match(&record)
                    {
                        self.cursor = Some(record.seq);
                        return Some(record_event(&record));
                    }
                }
                Ok(VmLogNotice::Cleared(_)) => return Some(Event::default().event("cleared")),
                Ok(VmLogNotice::Purged(_)) => {
                    self.is_done = true;
                    return Some(Event::default().event("deleted"));
                }
                Err(RecvError::Lagged(_)) => {
                    self.is_done = true;
                    return Some(Event::default().event("reset"));
                }
                Err(RecvError::Closed) => return None,
            }
        }
    }
}

fn record_event(record: &firemage_wire_vm_log::VmLogRecord) -> Event {
    let data = serde_json::to_string(record).unwrap_or_default();
    Event::default()
        .event("record")
        .id(record.seq.to_string())
        .data(data)
}
