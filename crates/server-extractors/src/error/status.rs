use axum::http::StatusCode;
use firemage_errors::{Expected, Kind};
use firemage_outbound::OutboundFailure;
use sea_orm::{DbErr, SqlErr};

/// The status for a handler error: each failure the code anticipates has its own, and an
/// unplanned one is a 500 so it is never mistaken for a caller's mistake.
pub(super) fn of(error: &anyhow::Error) -> StatusCode {
    if let Some(kind) = Expected::kind_of(error) {
        return match kind {
            Kind::Invalid => StatusCode::BAD_REQUEST,
            Kind::Unauthorized => StatusCode::UNAUTHORIZED,
            Kind::Forbidden => StatusCode::FORBIDDEN,
            Kind::NotFound => StatusCode::NOT_FOUND,
            Kind::Conflict => StatusCode::CONFLICT,
            Kind::TooMany => StatusCode::TOO_MANY_REQUESTS,
            Kind::Upstream => StatusCode::BAD_GATEWAY,
            Kind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        };
    }
    if is_conflict(error) {
        StatusCode::CONFLICT
    } else if error.is::<firemage_queries::CredentialRevoked>() {
        StatusCode::UNAUTHORIZED
    } else if error.is::<firemage_queries::NotFound>() {
        StatusCode::NOT_FOUND
    } else if error.is::<firemage_runtime::TooLarge>() {
        StatusCode::PAYLOAD_TOO_LARGE
    } else if firemage_network::HostUnavailable::of(error).is_some() {
        StatusCode::SERVICE_UNAVAILABLE
    } else if let Some(error) = error.downcast_ref::<DbErr>() {
        database(error)
    } else if let Some(failure) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<OutboundFailure>())
    {
        outbound(*failure)
    } else if error.chain().any(|cause| cause.is::<reqwest::Error>()) {
        StatusCode::BAD_GATEWAY
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

fn is_conflict(error: &anyhow::Error) -> bool {
    error.is::<firemage_config::RevisionConflict>()
        || error.is::<firemage_queries::CatalogRevisionConflict>()
        || error.is::<firemage_queries::CatalogInUse>()
        || error.is::<firemage_runtime_netmon::CaptureActive>()
        || error.is::<firemage_runtime::NoMainTerminal>()
        || error.is::<firemage_runtime::VmRevisionConflict>()
        || error.is::<firemage_runtime::VmUpdateDeferred>()
        || error.is::<firemage_runtime::MountRetryConflict>()
        || error.is::<firemage_runtime::ShellSessionConflict>()
}

// A proxy or destination that fails is the remote's; a route the host refuses is policy.
fn outbound(failure: OutboundFailure) -> StatusCode {
    match failure {
        OutboundFailure::ProxyStatus(_)
        | OutboundFailure::ProxyRefused
        | OutboundFailure::DestinationTls
        | OutboundFailure::HttpRequest => StatusCode::BAD_GATEWAY,
        OutboundFailure::ProxyDnsUndelegated => StatusCode::BAD_REQUEST,
        OutboundFailure::MetadataDestination => StatusCode::FORBIDDEN,
        OutboundFailure::HttpSetup => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

// A write that lost a race to a duplicate or a removed reference conflicts with current state;
// every other database failure is the host's.
fn database(error: &DbErr) -> StatusCode {
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_) | SqlErr::ForeignKeyConstraintViolation(_)) => {
            StatusCode::CONFLICT
        }
        _ if matches!(error, DbErr::RecordNotFound(_)) => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[cfg(test)]
mod tests;
