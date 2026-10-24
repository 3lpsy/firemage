use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceBind {
    #[serde(deserialize_with = "canonical_address")]
    pub address: IpAddr,
    pub port: u16,
}
impl ServiceBind {
    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.address.to_canonical(), self.port)
    }
    pub fn is_overlapping(&self, other: &Self) -> bool {
        let (left, right) = (self.address.to_canonical(), other.address.to_canonical());
        self.port == other.port
            && left.is_ipv4() == right.is_ipv4()
            && (left == right || left.is_unspecified() || right.is_unspecified())
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSecretRef {
    pub secret: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceTlsIdentity {
    pub hostnames: Vec<String>,
    pub certificate: ServiceSecretRef,
    pub private_key: ServiceSecretRef,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceFrontendTls {
    pub identities: Vec<ServiceTlsIdentity>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ServiceListener {
    Tcp {
        bind: ServiceBind,
    },
    Udp {
        bind: ServiceBind,
    },
    TlsPassthrough {
        bind: ServiceBind,
    },
    TlsStream {
        bind: ServiceBind,
        tls: ServiceFrontendTls,
        #[serde(default)]
        alpn: Vec<String>,
    },
    Http {
        bind: ServiceBind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tls: Option<ServiceFrontendTls>,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceListenerMode {
    Tcp,
    Udp,
    TlsPassthrough,
    TlsStream,
    Http,
}
impl ServiceListener {
    pub fn bind(&self) -> &ServiceBind {
        match self {
            Self::Tcp { bind }
            | Self::Udp { bind }
            | Self::TlsPassthrough { bind }
            | Self::TlsStream { bind, .. }
            | Self::Http { bind, .. } => bind,
        }
    }
    pub fn mode(&self) -> ServiceListenerMode {
        match self {
            Self::Tcp { .. } => ServiceListenerMode::Tcp,
            Self::Udp { .. } => ServiceListenerMode::Udp,
            Self::TlsPassthrough { .. } => ServiceListenerMode::TlsPassthrough,
            Self::TlsStream { .. } => ServiceListenerMode::TlsStream,
            Self::Http { .. } => ServiceListenerMode::Http,
        }
    }
    pub fn tls(&self) -> Option<&ServiceFrontendTls> {
        match self {
            Self::TlsStream { tls, .. } | Self::Http { tls: Some(tls), .. } => Some(tls),
            _ => None,
        }
    }
    pub fn is_udp(&self) -> bool {
        matches!(self, Self::Udp { .. })
    }
    pub fn is_hostname_routed(&self) -> bool {
        !matches!(self, Self::Tcp { .. } | Self::Udp { .. })
    }
    pub fn is_bind_conflicting(&self, other: &Self) -> bool {
        self.is_udp() == other.is_udp() && self.bind().is_overlapping(other.bind())
    }
}

fn canonical_address<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<IpAddr, D::Error> {
    Ok(IpAddr::deserialize(deserializer)?.to_canonical())
}
