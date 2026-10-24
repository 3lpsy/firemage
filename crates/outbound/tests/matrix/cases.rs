use super::fixtures::*;
use firemage_outbound::{
    ClientPolicy, ConnectionAuthorizer, NoSecrets, PublicResolver, RoutedClient,
};
use firemage_outbound_types::{DelegatedHosts, DestinationDns};
use std::{sync::Arc, time::Duration};

struct Authorized;
#[async_trait::async_trait]
impl ConnectionAuthorizer for Authorized {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

fn route(
    proxy: Option<firemage_egress_policy::UpstreamProxy>,
    dns: DestinationDns,
    ca: Option<String>,
) -> RoutedClient {
    RoutedClient::new(
        ClientPolicy {
            require_proxy: proxy.is_some(),
            proxy,
            timeout: Duration::from_secs(5),
            ..Default::default()
        },
        dns,
        PublicResolver::new(&["origin.test".into(), "proxyonly.test".into()]),
        DelegatedHosts::new(vec!["origin.test".into(), "proxyonly.test".into()]).unwrap(),
        Arc::new(NoSecrets),
        Arc::new(Authorized),
        ca,
    )
    .unwrap()
}

async fn get(route: &RoutedClient, host: &str, port: u16) -> anyhow::Result<String> {
    let request = reqwest::Request::new(
        reqwest::Method::GET,
        format!("https://{host}:{port}/resource").parse().unwrap(),
    );
    Ok(route.execute(request).await?.text().await?)
}

pub async fn run() {
    let (_dns_task, queries) = dns().await;
    let (origin_ca, origin_tls) = certificate();
    let (proxy_ca, proxy_tls) = certificate();
    let (_origin, destination, requests) = origin(origin_tls).await;
    let direct = route(None, DestinationDns::Server, Some(origin_ca.clone()));
    assert_eq!(
        get(&direct, "origin.test", destination.port())
            .await
            .unwrap(),
        "ok"
    );
    assert!(
        queries
            .lock()
            .unwrap()
            .iter()
            .any(|host| host == "origin.test")
    );
    queries.lock().unwrap().clear();
    requests.lock().unwrap().clear();

    for scheme in ["http", "https", "socks5"] {
        let (_proxy, address, targets) = proxy(scheme, proxy_tls.clone()).await;
        for dns in [DestinationDns::Server, DestinationDns::Proxy] {
            let proxy = firemage_egress_policy::UpstreamProxy {
                url: format!("{scheme}://proxy.test:{}", address.port()),
                dns,
                ca_pem: Some(proxy_ca.clone()),
                username: None,
                password: None,
                ca_secret: None,
                udp: None,
                delegated_dns_hosts: Default::default(),
            };
            let client = route(Some(proxy.clone()), dns, Some(origin_ca.clone()));
            let host = if dns == DestinationDns::Server {
                "origin.test"
            } else {
                "proxyonly.test"
            };
            assert_eq!(
                get(&client, host, destination.port()).await.unwrap(),
                "ok",
                "{scheme} {dns:?}"
            );
            let recorded = std::mem::take(&mut *queries.lock().unwrap());
            assert!(recorded.iter().any(|name| name == "proxy.test"));
            assert_eq!(
                recorded.iter().any(|name| name == host),
                dns == DestinationDns::Server,
                "{scheme} {dns:?}: {recorded:?}"
            );
            let target = targets.lock().unwrap().pop().unwrap();
            let expected = if dns == DestinationDns::Server {
                format!("127.0.0.1:{}", destination.port())
            } else {
                format!("{host}:{}", destination.port())
            };
            let prefix = if scheme == "socks5" {
                if dns == DestinationDns::Server {
                    "ip:"
                } else {
                    "name:"
                }
            } else {
                ""
            };
            assert_eq!(target, format!("{prefix}{expected}"));
            let request = requests.lock().unwrap().pop().unwrap().to_ascii_lowercase();
            assert!(request.contains(&format!("host: {host}:{}\r\n", destination.port())));
            println!("PASS {scheme} {dns:?}: DNS={recorded:?}, target={target}");

            let missing_ca = route(Some(proxy), dns, None);
            assert!(get(&missing_ca, host, destination.port()).await.is_err());
            assert!(requests.lock().unwrap().is_empty());
            targets.lock().unwrap().clear();
            queries.lock().unwrap().clear();
        }
        if scheme == "https" {
            let upstream = firemage_egress_policy::UpstreamProxy {
                url: format!("https://proxy.test:{}", address.port()),
                dns: DestinationDns::Server,
                ca_pem: Some(origin_ca.clone()),
                username: None,
                password: None,
                ca_secret: None,
                udp: None,
                delegated_dns_hosts: Default::default(),
            };
            assert!(
                get(
                    &route(
                        Some(upstream.clone()),
                        DestinationDns::Server,
                        Some(origin_ca.clone())
                    ),
                    "origin.test",
                    destination.port()
                )
                .await
                .is_err()
            );
            assert!(
                targets.lock().unwrap().is_empty(),
                "destination CA cannot authenticate the HTTPS proxy"
            );
            let (_malicious, malicious, seen) = origin(proxy_tls.clone()).await;
            let mut upstream = upstream;
            upstream.ca_pem = Some(proxy_ca.clone());
            assert!(
                get(
                    &route(
                        Some(upstream),
                        DestinationDns::Server,
                        Some(origin_ca.clone())
                    ),
                    "origin.test",
                    malicious.port()
                )
                .await
                .is_err()
            );
            assert!(
                seen.lock().unwrap().is_empty(),
                "trusted proxy certificate must not authenticate the destination"
            );
            queries.lock().unwrap().clear();
        }
    }
}
