use super::*;

#[test]
fn only_confirmed_transport_kinds_allow_availability_retry() {
    for kind in [
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::ConnectionReset,
        io::ErrorKind::TimedOut,
    ] {
        assert!(is_unavailable(&anyhow::Error::from(io::Error::new(
            kind,
            "opaque private transport detail"
        ))));
    }
    for kind in [
        io::ErrorKind::InvalidData,
        io::ErrorKind::InvalidInput,
        io::ErrorKind::PermissionDenied,
    ] {
        assert!(!is_unavailable(&anyhow::Error::from(io::Error::new(
            kind,
            "stable failure"
        ))));
    }
    assert_eq!(Unavailable.to_string(), "outbound transport is unavailable");
}
