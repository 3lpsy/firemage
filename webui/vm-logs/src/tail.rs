use dioxus::prelude::*;
use firemage_wire_vm_log::VmLogRecord;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure};

/// What the server-sent event stream reports.
#[derive(Clone, Debug, PartialEq)]
pub enum TailEvent {
    Record(Box<VmLogRecord>),
    /// The log was cleared; the lines on screen are gone.
    Cleared,
    /// The VM was deleted; the stream has ended.
    Deleted,
    /// The tail fell behind; re-read, then tail from the new cursor.
    Reset,
}

impl TailEvent {
    /// Parses one named event; unknown names and malformed records are dropped.
    pub fn parse(name: &str, data: &str) -> Option<Self> {
        match name {
            "record" => serde_json::from_str(data)
                .ok()
                .map(|r| Self::Record(Box::new(r))),
            "cleared" => Some(Self::Cleared),
            "deleted" => Some(Self::Deleted),
            "reset" => Some(Self::Reset),
            _ => None,
        }
    }
}

struct Source {
    events: web_sys::EventSource,
    _listeners: Vec<Closure<dyn FnMut(web_sys::MessageEvent)>>,
}

impl Drop for Source {
    fn drop(&mut self) {
        self.events.close();
    }
}

/// Tails `url` while mounted; key it by the URL so a filter change reconnects.
#[component]
pub fn LiveTail(url: String, onevent: EventHandler<TailEvent>) -> Element {
    // Browser callbacks only queue events; the effect below hands them over inside Dioxus.
    let mut inbox = use_signal(Vec::<TailEvent>::new);
    let source = use_hook(|| Rc::new(RefCell::new(None::<Source>)));
    use_hook({
        let source = source.clone();
        move || {
            // Same-origin, so the session cookie goes along without credentials mode.
            let Ok(events) = web_sys::EventSource::new(&url) else {
                return;
            };
            let listeners = ["record", "cleared", "deleted", "reset"]
                .into_iter()
                .map(|name| {
                    let listener = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
                        move |event: web_sys::MessageEvent| {
                            let data = event.data().as_string().unwrap_or_default();
                            if let Some(event) = TailEvent::parse(name, &data) {
                                inbox.write().push(event);
                            }
                        },
                    );
                    let _ = events
                        .add_event_listener_with_callback(name, listener.as_ref().unchecked_ref());
                    listener
                })
                .collect();
            *source.borrow_mut() = Some(Source {
                events,
                _listeners: listeners,
            });
        }
    });
    use_drop({
        let source = source.clone();
        move || {
            source.borrow_mut().take();
        }
    });
    use_effect(move || {
        if inbox.read().is_empty() {
            return;
        }
        let events = std::mem::take(&mut *inbox.write());
        for event in events {
            if event == TailEvent::Deleted {
                // The server ends the stream; stop the browser from reconnecting.
                if let Some(source) = source.borrow().as_ref() {
                    source.events.close();
                }
            }
            onevent.call(event);
        }
    });
    rsx! {}
}
