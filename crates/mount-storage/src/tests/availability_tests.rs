use crate::availability::request_error;

#[test]
fn transport_availability_is_typed_while_authorization_errors_stay_terminal() {
    let error = request_error(firemage_outbound::Unavailable.into());
    assert!(error.downcast_ref::<crate::SourceUnavailable>().is_some());
    for message in [
        "provider access denied",
        "certificate identity mismatch",
        "private destination requires authorization",
    ] {
        let error = request_error(anyhow::Error::msg(message));
        assert!(error.downcast_ref::<crate::SourceUnavailable>().is_none());
        assert_eq!(error.to_string(), "object storage request failed");
    }
}
