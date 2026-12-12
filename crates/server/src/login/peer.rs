use crate::App;
use axum::{
    extract::{ConnectInfo, FromRequestParts},
    http::request::Parts,
};
use std::{
    convert::Infallible,
    net::{IpAddr, SocketAddr},
};

/// The remote address a login is budgeted under. Loopback and Unix-socket callers, such as a
/// local reverse proxy whose clients cannot be told apart, share only the global window.
pub struct Peer(pub(crate) Option<IpAddr>);
impl FromRequestParts<App> for Peer {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &App) -> Result<Self, Infallible> {
        let address = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip().to_canonical());
        Ok(Self(address.filter(|address| !address.is_loopback())))
    }
}
