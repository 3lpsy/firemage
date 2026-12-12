use crate::backend::Backend;
use firemage_wire::{
    NetworkClear, NetworkClearResult, NetworkEventFilter, NetworkEventList, NetworkSummary,
};

/// Route path plus the filter as a query string, every value percent-encoded.
fn query(path: &str, filter: &NetworkEventFilter) -> anyhow::Result<String> {
    let mut url = reqwest::Url::parse("http://localhost/")?;
    url.set_path(path);
    {
        let mut pairs = url.query_pairs_mut();
        let mut pair = |key: &str, value: Option<String>| {
            if let Some(value) = value {
                pairs.append_pair(key, &value);
            }
        };
        pair("run", filter.run.clone());
        pair("kind", filter.kind.clone());
        pair(
            "protocol",
            filter.protocol.map(|protocol| {
                match protocol {
                    firemage_wire::NetworkProtocol::Http => "http",
                    firemage_wire::NetworkProtocol::WebSocket => "websocket",
                }
                .to_owned()
            }),
        );
        pair("verdict", filter.verdict.map(|v| v.as_str().to_owned()));
        pair("q", filter.q.clone());
        pair("port", filter.port.map(|v| v.to_string()));
        pair("since", filter.since.map(|v| v.to_string()));
        pair("until", filter.until.map(|v| v.to_string()));
        pair("before", filter.before.map(|v| v.to_string()));
        pair("limit", filter.limit.map(|v| v.to_string()));
    }
    Ok(format!(
        "{path}{}",
        url.query().map(|q| format!("?{q}")).unwrap_or_default()
    ))
}
fn run_query(path: &str, run: Option<&str>) -> String {
    match run {
        Some(run) => format!("{path}?run={run}"),
        None => path.to_owned(),
    }
}

impl Backend {
    pub async fn network_events(
        &self,
        id: &str,
        filter: &NetworkEventFilter,
    ) -> anyhow::Result<NetworkEventList> {
        match self {
            Self::Remote(client) => {
                client
                    .get(&query(&format!("/v1/vms/{id}/network"), filter)?)
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .netmon()
                    .network_events(&direct.owner, id, filter)
                    .await
            }
        }
    }
    pub async fn network_summary(
        &self,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkSummary> {
        match self {
            Self::Remote(client) => {
                client
                    .get(&run_query(&format!("/v1/vms/{id}/network/summary"), run))
                    .await
            }
            Self::Direct(direct) => {
                direct
                    .runtime()
                    .netmon()
                    .network_summary(&direct.owner, id, run)
                    .await
            }
        }
    }
    /// Direct mode's single operator is its administrator, so the clear needs no extra gate.
    pub async fn clear_network(
        &self,
        id: &str,
        run: Option<&str>,
    ) -> anyhow::Result<NetworkClearResult> {
        let request = NetworkClear {
            run: run.map(str::to_owned),
        };
        match self {
            Self::Remote(client) => {
                client
                    .post(&format!("/v1/vms/{id}/network/clear"), &request)
                    .await
            }
            Self::Direct(direct) => {
                let result = direct
                    .runtime()
                    .netmon()
                    .clear_network(&direct.owner, id, run)
                    .await?;
                direct.record("network.clear", id).await?;
                Ok(result)
            }
        }
    }
    /// JSON lines of every filtered row; direct mode pages through the same query.
    pub async fn network_export(
        &self,
        id: &str,
        filter: NetworkEventFilter,
    ) -> anyhow::Result<String> {
        match self {
            Self::Remote(client) => {
                let bytes = client
                    .get_bytes(
                        &query(&format!("/v1/vms/{id}/network/export"), &filter)?,
                        256 * 1024 * 1024,
                    )
                    .await?;
                Ok(String::from_utf8(bytes)?)
            }
            Self::Direct(direct) => {
                let mut filter = filter;
                let mut lines = String::new();
                loop {
                    let page = direct
                        .runtime()
                        .netmon()
                        .network_event_page(&direct.owner, id, &filter)
                        .await?;
                    for event in &page.events {
                        lines.push_str(&serde_json::to_string(event)?);
                        lines.push('\n');
                    }
                    match page.next_before {
                        Some(before) if lines.len() < 256 * 1024 * 1024 => {
                            filter.before = Some(before)
                        }
                        _ => return Ok(lines),
                    }
                }
            }
        }
    }
    pub async fn download_network_pcap(
        &self,
        id: &str,
        run: Option<&str>,
        output: &std::path::Path,
    ) -> anyhow::Result<u64> {
        match self {
            Self::Remote(client) => {
                client
                    .download_to(
                        &run_query(&format!("/v1/vms/{id}/network/pcap"), run),
                        output,
                        64 * 1024 * 1024 * 1024,
                    )
                    .await
            }
            Self::Direct(direct) => {
                let mut merged = direct
                    .runtime()
                    .netmon()
                    .network_pcap(&direct.owner, id, run)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("no packet capture for this scope"))?;
                let output = output.to_path_buf();
                tokio::task::spawn_blocking(move || {
                    let parent = output
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(std::path::Path::new("."));
                    let mut file = tempfile::NamedTempFile::new_in(parent)?;
                    let size = std::io::copy(&mut merged, &mut file)?;
                    file.persist_noclobber(&output)
                        .map_err(|error| error.error)?;
                    anyhow::Ok(size)
                })
                .await?
            }
        }
    }
}
