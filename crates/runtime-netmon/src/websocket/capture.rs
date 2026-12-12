use super::super::{capture::Capture, sink::convert};
use firemage_egress_proxy::{ProxyEvent, WebSocketSink};
use firemage_wire::{NetworkEvent, WebSocketSession, WebSocketState};
use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
};

pub(crate) const MAX_SESSIONS: usize = 128;
pub(crate) type Sessions = HashMap<String, Snapshot>;

pub(crate) struct Snapshot {
    pub event: NetworkEvent,
    pub session: WebSocketSession,
    pub persisted: bool,
    pub dirty: bool,
}

struct SessionSink {
    capture: Arc<Capture>,
    id: String,
}
impl WebSocketSink for SessionSink {
    fn update(&self, event: ProxyEvent) {
        if event.vm != self.capture.vm_id {
            return;
        }
        let event = convert(event, self.capture.guest);
        let Ok(Some(session)) = WebSocketSession::from_detail(event.detail.as_ref()) else {
            return;
        };
        let Ok(mut sessions) = self.capture.websockets.lock() else {
            return;
        };
        let Some(snapshot) = sessions.get_mut(&self.id) else {
            return;
        };
        if session.session_id != self.id
            || snapshot.session.is_terminal()
            || session.revision <= snapshot.session.revision
            || session.started_at_ms != snapshot.session.started_at_ms
            || session.updated_at_ms < snapshot.session.updated_at_ms
            || event.bytes_in < snapshot.event.bytes_in
            || event.bytes_out < snapshot.event.bytes_out
            || event.duration_ms < snapshot.event.duration_ms
        {
            return;
        }
        snapshot.event.bytes_in = event.bytes_in;
        snapshot.event.bytes_out = event.bytes_out;
        snapshot.event.duration_ms = event.duration_ms;
        let (Some(detail), Ok(value)) = (
            snapshot
                .event
                .detail
                .as_mut()
                .and_then(|detail| detail.as_object_mut()),
            serde_json::to_value(&session),
        ) else {
            return;
        };
        detail.insert("websocket".into(), value);
        snapshot.session = session;
        snapshot.dirty = true;
    }
}

/// Binds once to the capture, so late traffic cannot be attributed to a subsequent Job run.
pub(crate) fn bind(capture: Arc<Capture>, event: ProxyEvent) -> Option<Arc<dyn WebSocketSink>> {
    if capture.admission_closed.is_cancelled() || event.vm != capture.vm_id {
        return None;
    }
    let event = convert(event, capture.guest);
    let session = WebSocketSession::from_detail(event.detail.as_ref())
        .ok()
        .flatten()?;
    if event.kind != firemage_wire::NetworkEventKind::Http
        || event.status != Some(101)
        || event.at != session.started_at_ms
    {
        capture.sink_dropped.fetch_add(1, Ordering::Relaxed);
        return None;
    }
    let id = session.session_id.clone();
    {
        let mut sessions = capture.websockets.lock().ok()?;
        if capture.admission_closed.is_cancelled() {
            return None;
        }
        if sessions.len() >= MAX_SESSIONS || sessions.contains_key(&id) {
            capture.sink_dropped.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        sessions.insert(
            id.clone(),
            Snapshot {
                event,
                session,
                persisted: false,
                dirty: true,
            },
        );
    }
    Some(Arc::new(SessionSink { capture, id }))
}

/// Any remaining open snapshot closes before the capture writer's final flush.
pub(crate) fn close(capture: &Capture) {
    let Ok(mut sessions) = capture.websockets.lock() else {
        return;
    };
    let Ok(reason) = capture.stop_reason.lock().map(|reason| reason.websocket()) else {
        return;
    };
    for snapshot in sessions.values_mut() {
        if snapshot.session.is_terminal() {
            continue;
        }
        snapshot.session.state = WebSocketState::ObservationEnded;
        snapshot.session.termination = Some(reason);
        snapshot.session.revision = snapshot
            .session
            .revision
            .saturating_add(1)
            .min(i64::MAX as u64);
        let (Some(detail), Ok(value)) = (
            snapshot
                .event
                .detail
                .as_mut()
                .and_then(|detail| detail.as_object_mut()),
            serde_json::to_value(&snapshot.session),
        ) else {
            continue;
        };
        detail.insert("websocket".into(), value);
        snapshot.dirty = true;
    }
}
