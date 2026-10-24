use crate::bus::{self, Selected};
use anyhow::{Context, Result, ensure};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};
use zbus::{MatchRule, MessageStream, message::Type, zvariant::OwnedValue};

pub async fn values(address: &str, milliseconds: u64) -> Result<Value> {
    let connection = bus::connect().await?;
    let own = Selected::find(&bus::objects(&connection).await?, address)?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.bluez")?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut stream = MessageStream::for_match_rule(rule, &connection, Some(32)).await?;
    println!("{}", json!({"listening": true, "device": own.device}));
    let deadline = tokio::time::sleep(Duration::from_millis(milliseconds));
    tokio::pin!(deadline);
    let mut received = Vec::new();
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            message = stream.next() => {
                let message = message.context("bus signal stream ended")??;
                let (interface, properties, _): (String, HashMap<String, OwnedValue>, Vec<String>) = message.body().deserialize()?;
                if (interface == "org.bluez.GattCharacteristic1" || interface == "org.bluez.GattDescriptor1")
                    && let Some(value) = properties.get("Value") {
                        ensure!(received.len() < 32, "unexpected GATT event flood");
                        let bytes = Vec::<u8>::try_from(value.try_clone()?)?;
                        received.push(json!({"path": message.header().path().map(ToString::to_string), "value": bytes}));
                }
            }
        }
    }
    Ok(json!({"values": received}))
}
