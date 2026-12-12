use super::AwsCredentials;

#[test]
fn credentials_never_print() {
    const SENTINEL: &str = "sentinel-0123456789abcdef";
    let credentials = AwsCredentials {
        access_key: SENTINEL.into(),
        secret_key: SENTINEL.into(),
        session_token: Some(SENTINEL.into()),
        expires_at: None,
    };
    assert!(!format!("{credentials:?}").contains(SENTINEL));
}
