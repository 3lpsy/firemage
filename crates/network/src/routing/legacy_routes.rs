use super::fingerprints;
use anyhow::{Context, ensure};
use firemage_network_types::GuestGateway;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LegacyRoute {
    pub ipv6: bool,
    pair: GuestGateway,
    tap: String,
    arguments: Vec<String>,
}
impl LegacyRoute {
    pub fn prove(raw: &Value, pair: GuestGateway, tap: &str) -> anyhow::Result<Self> {
        let row = raw.as_object().context("legacy route is not an object")?;
        ensure!(
            row.keys().all(|key| [
                "dst", "dev", "protocol", "scope", "metric", "flags", "pref", "table", "type"
            ]
            .contains(&key.as_str())),
            "legacy route has unknown attributes"
        );
        ensure!(
            fingerprints::table(raw)? == 254
                && fingerprints::exact_destination(raw) == Some(pair.guest())
                && raw["dev"] == tap,
            "legacy route does not match the exact main-table guest/TAP"
        );
        ensure!(
            raw.get("protocol").is_none()
                || fingerprints::numeric(&raw["protocol"]) == Some(3)
                || raw["protocol"] == "boot",
            "legacy route protocol differs"
        );
        ensure!(
            fingerprints::kind(raw) == Some(1)
                && raw.get("flags").is_none_or(|flags| flags
                    .as_array()
                    .is_some_and(|flags| flags.is_empty() || flags == &[Value::from("linkdown")])),
            "legacy route has foreign type/flags"
        );
        let scope = match raw.get("scope") {
            None => "global",
            Some(value) if value == "link" || fingerprints::numeric(value) == Some(253) => "link",
            Some(value) if value == "global" || fingerprints::numeric(value) == Some(0) => "global",
            _ => anyhow::bail!("invalid legacy scope"),
        };
        ensure!(
            scope == if pair.is_ipv6() { "global" } else { "link" },
            "legacy route scope differs"
        );
        let metric = raw
            .get("metric")
            .map(fingerprints::numeric)
            .unwrap_or(Some(0))
            .context("invalid legacy metric")?;
        ensure!(
            metric == if pair.is_ipv6() { 1024 } else { 0 },
            "legacy route metric differs"
        );
        ensure!(
            raw.get("pref")
                .is_none_or(|preference| preference == "medium" || preference == 0),
            "legacy route preference differs"
        );
        let arguments = vec![
            if pair.is_ipv6() { "-6" } else { "-4" }.into(),
            "route".into(),
            "del".into(),
            format!("{}/{}", pair.guest(), if pair.is_ipv6() { 128 } else { 32 }),
            "table".into(),
            "254".into(),
            "proto".into(),
            "3".into(),
            "scope".into(),
            scope.into(),
            "metric".into(),
            metric.to_string(),
            "dev".into(),
            tap.into(),
        ];
        Ok(Self {
            ipv6: pair.is_ipv6(),
            pair,
            tap: tap.into(),
            arguments,
        })
    }
    pub async fn remove(&self, mutation: &super::Mutation) -> anyhow::Result<()> {
        let rows = mutation
            .json(
                "ip",
                &[
                    if self.ipv6 { "-6" } else { "-4" },
                    "-j",
                    "-N",
                    "route",
                    "show",
                    "table",
                    "all",
                ],
            )
            .await?;
        ensure!(
            rows.as_array().is_some_and(|rows| rows
                .iter()
                .any(
                    |row| Self::prove(row, self.pair, &self.tap).is_ok_and(|route| route == *self)
                )),
            "legacy route changed before its exact removal"
        );
        mutation
            .ip(&self
                .arguments
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>())
            .await
    }
}
