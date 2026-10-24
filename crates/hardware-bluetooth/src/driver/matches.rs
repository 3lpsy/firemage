use crate::BusFrame;
use anyhow::{Result, ensure};
use std::collections::BTreeMap;
pub(super) fn string_body(frame: &BusFrame) -> Result<String> {
    ensure!(
        frame.header()?.signature().to_string() == "s",
        "invalid D-Bus argument signature"
    );
    let body = frame.body();
    let (value, consumed): (String, _) = body.deserialize()?;
    ensure!(consumed == body.len(), "trailing D-Bus arguments");
    Ok(value)
}

pub(super) fn canonical_match(rule: &str, frontend: &str, own: &str) -> Result<String> {
    ensure!(
        !rule.is_empty() && rule.len() <= 1024,
        "invalid D-Bus match length"
    );
    let mut fields = BTreeMap::new();
    for item in rule.split(',') {
        let (key, value) = item
            .trim()
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("invalid D-Bus match"))?;
        let key = key.trim();
        let value = value
            .trim()
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
            .ok_or_else(|| anyhow::anyhow!("invalid D-Bus match quoting"))?;
        ensure!(
            matches!(
                key,
                "type" | "sender" | "interface" | "member" | "path" | "path_namespace" | "arg0"
            ) && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_.:/-".contains(&byte))
                && fields.insert(key.to_owned(), value.to_owned()).is_none(),
            "D-Bus match denied"
        );
    }
    ensure!(
        fields.get("type").is_some_and(|value| value == "signal"),
        "only D-Bus signal matches are allowed"
    );
    let driver = fields
        .get("interface")
        .is_some_and(|value| value == "org.freedesktop.DBus");
    if driver {
        ensure!(
            fields
                .get("member")
                .is_some_and(|value| value == "NameOwnerChanged")
                && fields
                    .get("arg0")
                    .is_some_and(|value| value == "org.bluez" || value == own),
            "D-Bus name match denied"
        );
    } else {
        ensure!(
            fields.get("interface").is_some_and(|value| matches!(
                value.as_str(),
                "org.freedesktop.DBus.ObjectManager"
                    | "org.freedesktop.DBus.Properties"
                    | "org.bluez.Adapter1"
                    | "org.bluez.Device1"
                    | "org.bluez.GattCharacteristic1"
            )),
            "D-Bus signal interface denied"
        );
    }
    let sender = if driver {
        "org.freedesktop.DBus"
    } else {
        frontend
    };
    ensure!(
        fields
            .get("sender")
            .is_none_or(|value| value == sender || (!driver && value == "org.bluez")),
        "D-Bus match sender denied"
    );
    fields.insert("sender".into(), sender.into());
    Ok(fields
        .into_iter()
        .map(|(key, value)| format!("{key}='{value}'"))
        .collect::<Vec<_>>()
        .join(","))
}
