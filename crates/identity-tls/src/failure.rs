#[derive(Clone, Copy, Debug)]
pub enum ConnectFailure {
    Deadline,
    Handshake,
    CertificateNotPresented,
    WorkerUnavailable,
}
impl ConnectFailure {
    pub fn description(self) -> (&'static str, &'static str) {
        match self {
            Self::Deadline => ("tls_deadline", "TLS handshake exceeded its deadline."),
            Self::Handshake => (
                "tls_handshake_failed",
                "TLS server verification or handshake failed; check server trust, hostname, and client certificate requirements.",
            ),
            Self::CertificateNotPresented => (
                "client_certificate_not_presented",
                "The server did not request a compatible client certificate; no HTTP request was sent.",
            ),
            Self::WorkerUnavailable => (
                "tls_worker_unavailable",
                "The TLS credential worker is unavailable; retry after recovery or unlock.",
            ),
        }
    }
}
impl std::fmt::Display for ConnectFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description().1)
    }
}
impl std::error::Error for ConnectFailure {}
