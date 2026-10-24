use std::fmt;

/// An outbound failure whose text Firemage wrote; only a proxy's status number comes from outside,
/// so callers may show it to the requester and log it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboundFailure {
    ProxyStatus(u16),
    ProxyRefused,
    DestinationTls,
    HttpSetup,
    HttpRequest,
    ProxyDnsUndelegated,
    MetadataDestination,
}

impl fmt::Display for OutboundFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProxyStatus(status) => {
                write!(formatter, "upstream proxy refused CONNECT with HTTP {status}")
            }
            Self::ProxyRefused => formatter
                .write_str("outbound connection refused by TLS, authentication or policy"),
            Self::DestinationTls => formatter.write_str("outbound destination TLS failed"),
            Self::HttpSetup => formatter.write_str("outbound HTTP setup failed"),
            Self::HttpRequest => formatter.write_str("outbound HTTP request failed"),
            Self::ProxyDnsUndelegated => formatter.write_str(
                "proxy DNS requires host-authorized delegation for this destination; select server DNS",
            ),
            Self::MetadataDestination => formatter
                .write_str("metadata and link-local destinations cannot use resource connections"),
        }
    }
}

impl std::error::Error for OutboundFailure {}
