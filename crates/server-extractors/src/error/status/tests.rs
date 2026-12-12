use super::of;
use axum::http::StatusCode;

// Anticipated failures keep their own status through added context; nothing unplanned is a 400.
#[test]
fn anticipated_failures_have_their_status_and_the_rest_are_500() {
    let cases = [
        (
            firemage_errors::invalid!("bad name"),
            StatusCode::BAD_REQUEST,
        ),
        (
            firemage_errors::unauthorized!("session expired"),
            StatusCode::UNAUTHORIZED,
        ),
        (
            firemage_errors::forbidden!("disabled by host policy"),
            StatusCode::FORBIDDEN,
        ),
        (
            firemage_errors::not_found!("no runs yet"),
            StatusCode::NOT_FOUND,
        ),
        (
            firemage_errors::too_many!("retry later"),
            StatusCode::TOO_MANY_REQUESTS,
        ),
        (
            firemage_errors::conflict!("VM is running"),
            StatusCode::CONFLICT,
        ),
        (
            firemage_errors::upstream!("VMM refused"),
            StatusCode::BAD_GATEWAY,
        ),
        (
            firemage_queries::NotFound("VM").into(),
            StatusCode::NOT_FOUND,
        ),
        (
            anyhow::Error::from(firemage_outbound::OutboundFailure::DestinationTls)
                .context("asset download failed"),
            StatusCode::BAD_GATEWAY,
        ),
        (
            firemage_outbound::OutboundFailure::MetadataDestination.into(),
            StatusCode::FORBIDDEN,
        ),
        (
            sea_orm::DbErr::Custom("disk I/O".into()).into(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            anyhow::anyhow!("unplanned"),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ];
    for (error, status) in cases {
        assert_eq!(of(&error.context("handling")), status);
    }
}
