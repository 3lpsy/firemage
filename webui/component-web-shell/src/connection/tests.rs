use super::{Connection, Verb};
use crate::{Tab, TabState, Target};

fn tab(target: Target, state: TabState) -> Tab {
    Tab {
        label: String::new(),
        user: None,
        program: String::new(),
        target,
        state,
        added: false,
        cwd: None,
    }
}

#[test]
fn ephemeral_shells_keep_disconnect_and_reconnect() {
    let shell = tab(Target::Ephemeral, TabState::Ephemeral);
    let open = Connection::from_event("connected", "");
    assert_eq!(open.status(&shell), ("connected", "Connected".into()));
    assert_eq!(open.verb(&shell), Some(Verb::Disconnect));
    let exited = Connection::from_event("exited", "3");
    assert_eq!(exited.status(&shell).1, "Shell exited (3)");
    assert_eq!(
        Connection::from_event("exited", "").status(&shell).1,
        "Shell exited"
    );
    for closed in [
        exited,
        Connection::Disconnected,
        Connection::Failed("x".into()),
    ] {
        assert_eq!(closed.verb(&shell), Some(Verb::Reconnect));
    }
}

#[test]
fn sessions_detach_reattach_and_start_again_after_they_exit() {
    let work = Target::Session("work".into());
    let running = tab(work.clone(), TabState::Running { attached: true });
    assert_eq!(Connection::Connected.status(&running).1, "Attached");
    assert_eq!(Connection::Connecting.verb(&running), Some(Verb::Detach));
    assert_eq!(
        Connection::Disconnected.verb(&running),
        Some(Verb::Reattach)
    );
    let exited = Connection::Exited(Some(0));
    assert_eq!(
        exited.status(&running).1,
        "Session exited (0) and was removed"
    );
    assert_eq!(exited.verb(&running), Some(Verb::Start));
    let fresh = tab(work, TabState::NotStarted);
    assert_eq!(Connection::Idle.status(&fresh).1, "Not started");
    assert_eq!(Connection::Idle.verb(&fresh), Some(Verb::Start));
}

#[test]
fn main_reattaches_after_it_exits_and_has_no_control_while_starting() {
    let main = tab(Target::Main, TabState::Exited(Some(1)));
    assert_eq!(
        Connection::Exited(Some(1)).verb(&main),
        Some(Verb::Reattach)
    );
    let starting = tab(Target::Main, TabState::Starting);
    assert_eq!(Connection::Idle.status(&starting).1, "Starting");
    assert_eq!(Connection::Idle.verb(&starting), None);
}

#[test]
fn a_takeover_or_lost_output_offers_reattach() {
    let work = tab(
        Target::Session("work".into()),
        TabState::Running { attached: true },
    );
    for (reason, text) in [
        ("taken-over", "Taken over by another client"),
        ("slow", "Fell behind the session's output"),
        ("requested", "Detached"),
    ] {
        let detached = Connection::from_event("detached", reason);
        assert_eq!(detached.status(&work).1, text);
        assert_eq!(detached.verb(&work), Some(Verb::Reattach));
    }
}
