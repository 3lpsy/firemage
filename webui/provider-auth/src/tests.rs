use super::*;
use dioxus::prelude::*;
use serde_json::{Value, json};

#[test]
fn delayed_refresh_cannot_restore_logout_or_overwrite_login() {
    fn app() -> Element {
        use_hook(|| {
            let auth = Auth {
                session: Signal::new(Value::Null),
                ready: Signal::new(true),
                error: Signal::new(String::new()),
                revision: Signal::new(0),
                pending_auth: Signal::new(None),
                mounted: Signal::new(Value::Null),
            };
            let signed_in = json!({"user":{"id":"first"},"csrf_token":"first-token"});
            let anonymous = json!({"user":null,"csrf_token":null});
            auth.replace_session(signed_in.clone());
            let before_logout = firemage_webui_provider_api::session_generation();
            auth.replace_session(anonymous.clone());
            auth.apply_refresh(before_logout, signed_in);
            assert_eq!(*auth.session.peek(), anonymous);

            let before_login = firemage_webui_provider_api::session_generation();
            let second = json!({"user":{"id":"second"},"csrf_token":"second-token"});
            auth.replace_session(second.clone());
            auth.apply_refresh(before_login, anonymous.clone());
            assert_eq!(*auth.session.peek(), second);
            let current = firemage_webui_provider_api::session_generation();
            auth.apply_refresh(current, second);
            assert_eq!(
                firemage_webui_provider_api::session_generation(),
                current,
                "unchanged polls must preserve pending requests"
            );

            let rendered_revision = auth.session_revision();
            let before_change = firemage_webui_provider_api::session_generation();
            let pending = auth.begin_auth_change();
            assert_eq!(
                auth.session_revision(),
                rendered_revision,
                "starting auth must not unmount its task scope"
            );
            let during_change = firemage_webui_provider_api::session_generation();
            assert_ne!(before_change, during_change);
            auth.apply_refresh(during_change, anonymous.clone());
            assert!(
                auth.session.peek()["user"].is_object(),
                "polls cannot re-adopt a session during auth"
            );
            let next = auth.begin_auth_change();
            drop(pending);
            assert!(
                auth.pending_auth.peek().is_some(),
                "older attempt cleanup cannot cancel a newer attempt"
            );
            drop(next);
            assert!(
                auth.pending_auth.peek().is_none(),
                "cancellation releases poll admission"
            );
            let current = firemage_webui_provider_api::session_generation();
            auth.apply_refresh(current, anonymous);
            assert!(auth.session.peek()["user"].is_null());
            assert_eq!(auth.session.peek()["session_expired"], true);
        });
        rsx! {}
    }
    VirtualDom::new(app).rebuild_in_place();
}

#[test]
fn an_expiry_keeps_the_pages_until_another_user_or_a_sign_out() {
    fn app() -> Element {
        use_hook(|| {
            let auth = Auth {
                session: Signal::new(Value::Null),
                ready: Signal::new(true),
                error: Signal::new(String::new()),
                revision: Signal::new(0),
                pending_auth: Signal::new(None),
                mounted: Signal::new(Value::Null),
            };
            let generation = firemage_webui_provider_api::session_generation;
            auth.replace_session(json!({"user":{"id":"first","admin":true},"csrf_token":"one"}));
            let mounted = auth.session_revision();
            auth.apply_refresh(generation(), json!({"user":null,"csrf_token":null}));
            assert!(auth.is_suspended());
            assert!(auth.is_admin(), "a suspended admin page keeps its view");
            assert_eq!(
                auth.session_revision(),
                mounted,
                "an expiry keeps the pages"
            );
            auth.apply_refresh(generation(), json!({"user":null,"oidc_enabled":false}));
            assert!(auth.is_suspended(), "a later poll keeps them too");

            auth.replace_session(json!({"user":{"id":"first","admin":true},"csrf_token":"two"}));
            assert!(!auth.is_suspended());
            assert_eq!(
                auth.session_revision(),
                mounted,
                "the same user resumes them"
            );

            auth.apply_refresh(generation(), json!({"user":null}));
            auth.replace_session(json!({"user":{"id":"second"},"csrf_token":"three"}));
            let remounted = auth.session_revision();
            assert_ne!(remounted, mounted, "another user remounts");

            auth.apply_refresh(generation(), json!({"user":null}));
            auth.discard_suspended();
            assert!(!auth.is_suspended());
            assert_ne!(auth.session_revision(), remounted, "signing out drops them");
        });
        rsx! {}
    }
    VirtualDom::new(app).rebuild_in_place();
}
