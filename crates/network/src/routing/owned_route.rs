use super::{
    context::PROTOCOL,
    fingerprints::{exact_destination, is_empty_flags, keys, kind, numeric, scope, table},
};
use anyhow::{Context, ensure};
use serde_json::Value;
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    pub ipv6: bool,
    pub table: u32,
    pub destination: IpAddr,
    pub device: Option<String>,
    pub source: Option<IpAddr>,
    pub unreachable: bool,
}
impl Route {
    pub fn owned(row: &Value, ipv6: bool) -> anyhow::Result<Self> {
        ensure!(
            keys(
                row,
                &[
                    "dst", "table", "type", "protocol", "scope", "dev", "prefsrc", "metric",
                    "flags", "pref"
                ]
            ),
            "route has unknown attributes or nexthops"
        );
        ensure!(
            numeric(&row["protocol"]) == Some(PROTOCOL),
            "route protocol is not owned"
        );
        ensure!(
            row.get("metric")
                .map(numeric)
                .unwrap_or(Some(if ipv6 { 1024 } else { 0 }))
                == Some(if ipv6 { 1024 } else { 0 }),
            "route has foreign metric"
        );
        ensure!(
            row.get("pref").is_none_or(|v| v == "medium" || v == 0),
            "route has foreign preference"
        );
        ensure!(
            row.get("flags").is_none_or(|v| v
                .as_array()
                .is_some_and(|v| v.is_empty() || v == &[Value::from("linkdown")])),
            "route has foreign flags"
        );
        let kind = kind(row).context("unknown route type")?;
        ensure!(matches!(kind, 1 | 7), "unexpected route type");
        let unreachable = kind == 7;
        ensure!(
            scope(row) == Some(if unreachable || ipv6 { 0 } else { 253 }),
            "unexpected route scope"
        );
        let destination = exact_destination(row).context("route is not an exact guest prefix")?;
        ensure!(destination.is_ipv6() == ipv6, "route family mismatch");
        let mut device = row
            .get("dev")
            .map(|v| {
                v.as_str()
                    .context("invalid route device")
                    .map(str::to_owned)
            })
            .transpose()?;
        let source = row
            .get("prefsrc")
            .map(|v| {
                v.as_str()
                    .context("invalid preferred source")?
                    .parse::<IpAddr>()
                    .map_err(anyhow::Error::from)
            })
            .transpose()?;
        // Linux reports its implicit loopback device for IPv6 unreachable routes.
        if unreachable && ipv6 && device.as_deref() == Some("lo") {
            device = None;
        }
        ensure!(
            if unreachable {
                device.is_none() && source.is_none() && is_empty_flags(row)
            } else {
                device.is_some() && source.is_some()
            },
            "incomplete owned route"
        );
        Ok(Self {
            ipv6,
            table: table(row)?,
            destination,
            device,
            source,
            unreachable,
        })
    }
    pub fn arguments(&self, operation: &str) -> Vec<String> {
        let mut args = vec![
            if self.ipv6 { "-6" } else { "-4" }.into(),
            "route".into(),
            operation.into(),
        ];
        if self.unreachable {
            args.push("unreachable".into());
        }
        args.extend([
            format!("{}/{}", self.destination, if self.ipv6 { 128 } else { 32 }),
            "table".into(),
            self.table.to_string(),
            "proto".into(),
            PROTOCOL.to_string(),
            "metric".into(),
            if self.ipv6 { "1024" } else { "0" }.into(),
            "scope".into(),
            if self.unreachable || self.ipv6 {
                "global"
            } else {
                "link"
            }
            .into(),
        ]);
        if let Some(device) = &self.device {
            args.extend(["dev".into(), device.clone()]);
        }
        if let Some(source) = self.source {
            args.extend(["src".into(), source.to_string()]);
        }
        args
    }
}
