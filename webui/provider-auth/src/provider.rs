use crate::Auth;
use dioxus::prelude::*;
use firemage_webui_provider_api::use_api;
use serde_json::Value;

pub fn use_auth() -> Auth {
    use_context()
}
pub fn use_auth_provider() -> Auth {
    let api = use_api();
    let mut auth = Auth {
        session: use_signal(|| Value::Null),
        ready: use_signal(|| false),
        error: use_signal(String::new),
        revision: use_signal(|| 0),
        pending_auth: use_signal(|| None),
        mounted: use_signal(|| Value::Null),
    };
    use_context_provider(|| auth);
    use_drop(firemage_webui_provider_rum::clear_user);
    let _listener = use_hook(move || {
        std::rc::Rc::new(firemage_webui_provider_api::on_session_expired(move || {
            let mut session = auth.session.peek().clone();
            session["user"] = Value::Null;
            session["csrf_token"] = Value::Null;
            session["session_expired"] = Value::Bool(true);
            auth.replace_session(session);
        }))
    });
    use_future(move || async move {
        let generation = firemage_webui_provider_api::session_generation();
        match api.get("/v1/browser/session").await {
            Ok(session) => auth.apply_refresh(generation, session),
            Err(error) if firemage_webui_provider_api::session_generation() == generation => {
                auth.error.set(error)
            }
            Err(_) => {}
        }
        auth.ready.set(true);
        loop {
            gloo_timers::future::TimeoutFuture::new(60_000).await;
            let generation = firemage_webui_provider_api::session_generation();
            if let Ok(session) = api.get("/v1/browser/session").await {
                auth.apply_refresh(generation, session);
            }
        }
    });
    auth
}
