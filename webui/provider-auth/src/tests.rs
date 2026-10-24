use super::*;

#[test]
fn delayed_refresh_cannot_restore_logout_or_overwrite_login() {
    fn app() -> Element {
        use_hook(|| {
            let auth = Auth {
                session: Signal::new(Value::Null),
                ready: Signal::new(true),
                error: Signal::new(String::new()),
                revision: Signal::new(0),
            };
            let signed_in = json!({"user":{"id":"first"},"csrf_token":"first-token"});
            let anonymous = json!({"user":null,"csrf_token":null});
            auth.replace_session(signed_in.clone());
            let before_logout = *auth.revision.peek();
            auth.replace_session(anonymous.clone());
            auth.apply_refresh(before_logout, signed_in);
            assert_eq!(*auth.session.peek(), anonymous);

            let before_login = *auth.revision.peek();
            let second = json!({"user":{"id":"second"},"csrf_token":"second-token"});
            auth.replace_session(second.clone());
            auth.apply_refresh(before_login, anonymous.clone());
            assert_eq!(*auth.session.peek(), second);
            let current = *auth.revision.peek();
            auth.apply_refresh(current, second);
            assert_eq!(
                *auth.revision.peek(),
                current,
                "unchanged polls must preserve pending requests"
            );

            let current = *auth.revision.peek();
            auth.apply_refresh(current, anonymous);
            assert!(auth.session.peek()["user"].is_null());
            assert_eq!(auth.session.peek()["session_expired"], true);
        });
        rsx! {}
    }
    VirtualDom::new(app).rebuild_in_place();
}
