use super::*;

#[test]
fn control_queue_overflow_stops_forwarding_instead_of_losing_releases() {
    let (outgoing, _receiver) = mpsc::channel(1);
    let context = Context {
        generation: 1,
        pending: Mutex::new(HashMap::new()),
        outgoing,
        cancel: CancellationToken::new(),
        events: Mutex::new(HashMap::new()),
        event_limit: 1,
    };
    context.release(1);
    assert!(!context.cancel.is_cancelled());
    context.release(2);
    assert!(context.cancel.is_cancelled());
}
