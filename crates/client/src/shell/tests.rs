use super::input::{self, Control, Heard, Queues};
use firemage_guest_protocol::{ClientMessage, encode_data};
use std::sync::{Arc, Mutex};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::{self, Message};

// The writer's queues with their senders, as `ShellChannel` holds them.
struct Senders {
    control: mpsc::Sender<Control>,
    input: mpsc::Sender<Vec<u8>>,
    size: watch::Sender<Option<(u16, u16)>>,
}

fn queues() -> (Senders, Queues) {
    let (control, control_queue) = mpsc::channel(2);
    let (input, input_queue) = mpsc::channel(input::INPUT_QUEUE);
    let (size, size_queue) = watch::channel(None);
    let queues = Queues {
        control: control_queue,
        input: input_queue,
        size: size_queue,
    };
    (
        Senders {
            control,
            input,
            size,
        },
        queues,
    )
}

// A sink that records frames and takes each one only once `gate` hands out a permit.
fn sink(
    written: Arc<Mutex<Vec<ClientMessage>>>,
    gate: Arc<Semaphore>,
) -> impl futures_util::Sink<Message, Error = tungstenite::Error> + Unpin {
    Box::pin(futures_util::sink::unfold(
        (),
        move |(), message: Message| {
            let (written, gate) = (written.clone(), gate.clone());
            async move {
                let text = message.into_text()?;
                written
                    .lock()
                    .unwrap()
                    .push(serde_json::from_str(&text).unwrap());
                gate.acquire().await.unwrap().forget();
                Ok(())
            }
        },
    ))
}

fn detach(senders: &Senders) {
    let (sent, _) = oneshot::channel();
    let message = ClientMessage::Detach;
    senders
        .control
        .try_send(Control { message, sent })
        .ok()
        .unwrap();
}

fn typed(text: &str) -> ClientMessage {
    ClientMessage::Input {
        data: encode_data(text.as_bytes()),
    }
}

#[tokio::test]
async fn control_goes_first_and_only_the_newest_size_is_sent() {
    let (senders, queues) = queues();
    for text in ["a", "b"] {
        senders.input.try_send(text.into()).unwrap();
    }
    for size in [(10, 20), (30, 40), (50, 60)] {
        senders.size.send_replace(Some(size));
    }
    detach(&senders);
    drop(senders);
    let written = Arc::default();
    let gate = Arc::new(Semaphore::new(16));
    input::write(sink(Arc::clone(&written), gate), queues, Heard::new())
        .await
        .unwrap();
    let resize = ClientMessage::Resize { rows: 50, cols: 60 };
    let expected = [ClientMessage::Detach, resize, typed("a"), typed("b")];
    assert_eq!(*written.lock().unwrap(), expected);
}

#[tokio::test]
async fn control_and_sizes_jump_ahead_of_input_behind_a_slow_write() {
    let (senders, queues) = queues();
    for text in ["a", "b"] {
        senders.input.try_send(text.into()).unwrap();
    }
    let written = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new(Semaphore::new(0));
    let sink = sink(Arc::clone(&written), Arc::clone(&gate));
    let writer = tokio::spawn(input::write(sink, queues, Heard::new()));
    while written.lock().unwrap().is_empty() {
        tokio::task::yield_now().await;
    }
    // "a" is being written; everything below is queued behind it.
    for size in [(10, 20), (30, 40)] {
        senders.size.send_replace(Some(size));
    }
    detach(&senders);
    drop(senders);
    gate.add_permits(16);
    writer.await.unwrap().unwrap();
    let resize = ClientMessage::Resize { rows: 30, cols: 40 };
    let expected = [typed("a"), ClientMessage::Detach, resize, typed("b")];
    assert_eq!(*written.lock().unwrap(), expected);
}

#[test]
fn older_servers_are_named_by_the_field_they_refuse() {
    let refused = |text: &str, field| super::too_old(anyhow::anyhow!("{text}"), field).to_string();
    let unknown = "Firemage HTTP 422: invalid shell request: unknown field `main`";
    assert!(refused(unknown, Some("main")).contains("predates vm attach"));
    let unknown = "Firemage HTTP 422: invalid shell request: unknown field `session`";
    assert!(refused(unknown, Some("session")).contains("predates named shell sessions"));
    assert!(refused("Firemage HTTP 405", None).contains("predates named shell sessions"));
    let other = "Firemage HTTP 422: invalid shell request: session names are 1-32 characters";
    assert_eq!(refused(other, Some("main")), other);
}
