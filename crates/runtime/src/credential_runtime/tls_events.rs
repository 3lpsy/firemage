use firemage_egress_proxy::ClientIdentityRequest;
#[derive(Clone, Copy, Debug)]
pub(super) enum Failure {
    Unavailable,
    Expired,
    OwnerDisabled,
    Revoked,
    TrustChanged,
    Canceled,
}
impl Failure {
    fn description(self) -> (&'static str, &'static str) {
        match self {
            Self::Unavailable => (
                "credential_unavailable",
                "HTTPS credential is not unlocked and granted to this VM.",
            ),
            Self::Expired => (
                "credential_expired",
                "HTTPS credential certificate or unlock has expired.",
            ),
            Self::OwnerDisabled => ("owner_disabled", "The credential owner is disabled."),
            Self::Revoked => (
                "credential_revoked",
                "The VM run or credential grant was revoked or changed.",
            ),
            Self::TrustChanged => (
                "server_trust_changed",
                "TLS server trust changed; a new credential worker is required.",
            ),
            Self::Canceled => ("request_canceled", "HTTPS request was canceled."),
        }
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description().1)
    }
}
impl std::error::Error for Failure {}
pub(super) async fn retain(
    db: &firemage_queries::DatabaseConnection,
    request: &ClientIdentityRequest,
    context: Option<(String, Option<String>, firemage_wire::ManagedIdentity)>,
    error: Option<&anyhow::Error>,
    duration: std::time::Duration,
) {
    let (owner, run, identity) = if let Some((owner, run, identity)) = context {
        (owner, run, Some(identity))
    } else {
        let Ok(vm) = firemage_queries::vm_by_id(db, &request.vm).await else {
            return;
        };
        (vm.owner_id, None, None)
    };
    let (reason, message) = match error {
        None => (
            "client_certificate_presented",
            "TLS handshake completed and the client certificate was presented; remote application authorization was not tested.",
        ),
        Some(error) => {
            if let Some(reason) = error.downcast_ref::<Failure>() {
                reason.description()
            } else if let Some(reason) =
                error.downcast_ref::<firemage_identity_tls::ConnectFailure>()
            {
                reason.description()
            } else {
                (
                    "credential_transport_failed",
                    "HTTPS credential transport failed before the HTTP request was sent.",
                )
            }
        }
    };
    let event = firemage_wire::IdentityEvent {
        id: uuid::Uuid::new_v4().to_string(),
        occurred_at: firemage_queries::now(),
        identity_id: Some(request.credential.identity_id.clone()),
        identity_alias: identity.as_ref().map(|identity| identity.alias.clone()),
        vm_id: Some(request.vm.clone()),
        run_id: run,
        actor_id: None,
        purpose: Some(firemage_wire::IdentityPurpose::HttpsClient),
        generation: identity.as_ref().map_or(0, |identity| identity.generation),
        action: "tls_handshake".into(),
        outcome: if error.is_none() { "allowed" } else { "denied" }.into(),
        reason: reason.into(),
        message: format!("https://{}:{}: {message}", request.host, request.port),
        fingerprint: identity.map(|identity| identity.active.fingerprint),
        remote_user: None,
        host_fingerprint: None,
        require_host_bound: None,
        destination_verified: error.is_none(),
        duration_ms: duration.as_millis().min(u64::MAX as u128) as u64,
        repeated: 1,
    };
    super::observations::queue(db.clone(), owner, event);
}
