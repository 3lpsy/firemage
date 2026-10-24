use super::matches::{canonical_match, string_body};
use crate::BusFrame;
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use zbus::message::{Flags, Type};

pub struct BusPolicy {
    frontend: String,
    unique: Option<String>,
    hello: Option<u32>,
    matches: BTreeMap<String, u32>,
    pending: BTreeSet<u32>,
}
impl BusPolicy {
    pub fn new(frontend: &str) -> Result<Self> {
        zbus::names::UniqueName::try_from(frontend)?;
        Ok(Self {
            frontend: frontend.into(),
            unique: None,
            hello: None,
            matches: BTreeMap::new(),
            pending: BTreeSet::new(),
        })
    }
    pub fn guest(&mut self, frame: &BusFrame) -> Result<Vec<u8>> {
        let header = frame.header()?;
        ensure!(
            header.message_type() == Type::MethodCall
                && !header.primary().flags().contains(Flags::NoReplyExpected)
                && !header
                    .primary()
                    .flags()
                    .contains(Flags::AllowInteractiveAuth),
            "D-Bus guest message denied"
        );
        ensure!(
            header
                .sender()
                .is_none_or(|sender| self.unique.as_deref() == Some(sender.as_str())),
            "D-Bus sender override denied"
        );
        let destination = header
            .destination()
            .ok_or_else(|| anyhow::anyhow!("D-Bus destination required"))?
            .as_str();
        let member = header
            .member()
            .ok_or_else(|| anyhow::anyhow!("D-Bus member required"))?
            .as_str();
        let serial = header.primary().serial_num().get();
        ensure!(
            self.pending.len() < 64 && !self.pending.contains(&serial),
            "D-Bus pending call limit exceeded"
        );
        let mut rewritten = None;
        if destination == "org.freedesktop.DBus" {
            ensure!(
                header
                    .path()
                    .is_some_and(|path| path.as_str() == "/org/freedesktop/DBus")
                    && header
                        .interface()
                        .is_some_and(|interface| interface.as_str() == "org.freedesktop.DBus"),
                "D-Bus driver scope denied"
            );
            match member {
                "Hello" => {
                    ensure!(
                        self.hello.is_none()
                            && self.unique.is_none()
                            && header.signature().to_string().is_empty(),
                        "D-Bus Hello denied"
                    );
                    self.hello = Some(serial);
                }
                "GetId" => {
                    ensure!(
                        self.unique.is_some() && header.signature().to_string().is_empty(),
                        "invalid D-Bus GetId"
                    );
                }
                "GetNameOwner" | "NameHasOwner" => {
                    let name = string_body(frame)?;
                    ensure!(
                        self.unique.is_some()
                            && (name == "org.bluez"
                                || name == "org.freedesktop.DBus"
                                || self.unique.as_deref() == Some(&name)),
                        "D-Bus name query denied"
                    );
                }
                "AddMatch" | "RemoveMatch" => {
                    let rule = canonical_match(
                        &string_body(frame)?,
                        &self.frontend,
                        self.unique
                            .as_deref()
                            .ok_or_else(|| anyhow::anyhow!("D-Bus Hello required"))?,
                    )?;
                    if member == "AddMatch" {
                        ensure!(
                            self.matches.values().sum::<u32>() < 64,
                            "D-Bus match rule limit exceeded"
                        );
                        *self.matches.entry(rule.clone()).or_default() += 1;
                    } else {
                        let count = self
                            .matches
                            .get_mut(&rule)
                            .ok_or_else(|| anyhow::anyhow!("D-Bus match unavailable"))?;
                        *count -= 1;
                        if *count == 0 {
                            self.matches.remove(&rule);
                        }
                    }
                    let message = zbus::Message::method_call("/org/freedesktop/DBus", member)?
                        .destination("org.freedesktop.DBus")?
                        .interface("org.freedesktop.DBus")?
                        .serial(header.primary().serial_num())
                        .build(&rule)?;
                    rewritten = Some(message.data().bytes().to_vec());
                }
                _ => anyhow::bail!("D-Bus driver operation denied"),
            }
        } else {
            ensure!(
                self.unique.is_some()
                    && (destination == "org.bluez" || destination == self.frontend),
                "D-Bus destination denied"
            );
            let interface = header
                .interface()
                .ok_or_else(|| anyhow::anyhow!("D-Bus interface required"))?
                .as_str();
            if interface == "org.freedesktop.DBus.Properties" && member == "Set" {
                ensure!(
                    header.signature() == <(String, String, zbus::zvariant::OwnedValue) as zbus::zvariant::Type>::SIGNATURE,
                    "invalid Bluetooth property request"
                );
                let ((name, key, value), length): (
                    (String, String, zbus::zvariant::OwnedValue),
                    _,
                ) = frame.body().deserialize()?;
                ensure!(
                    length == frame.body().len()
                        && name == "org.bluez.Adapter1"
                        && key == "Powered"
                        && bool::try_from(value)?,
                    "Bluetooth property mutation denied"
                );
            }
            ensure!(
                matches!(
                    (interface, member),
                    ("org.freedesktop.DBus.ObjectManager", "GetManagedObjects")
                        | ("org.freedesktop.DBus.Properties", "Get" | "GetAll" | "Set")
                        | ("org.freedesktop.DBus.Introspectable", "Introspect")
                        | ("org.freedesktop.DBus.Peer", "Ping" | "GetMachineId")
                        | (
                            "org.bluez.Adapter1",
                            "StartDiscovery"
                                | "StopDiscovery"
                                | "SetDiscoveryFilter"
                                | "GetDiscoveryFilters"
                        )
                        | ("org.bluez.Device1", "Connect" | "Disconnect")
                        | (
                            "org.bluez.GattCharacteristic1",
                            "ReadValue" | "WriteValue" | "StartNotify" | "StopNotify"
                        )
                        | ("org.bluez.GattDescriptor1", "ReadValue" | "WriteValue")
                ),
                "Bluetooth operation unsupported"
            );
        }
        self.pending.insert(serial);
        Ok(rewritten.unwrap_or_else(|| frame.data.bytes().to_vec()))
    }
    pub fn reply(&mut self, frame: &BusFrame) -> Result<()> {
        let header = frame.header()?;
        let sender = header.sender().map(|sender| sender.as_str()).unwrap_or("");
        ensure!(
            sender == "org.freedesktop.DBus" || sender == self.frontend,
            "private D-Bus sender denied"
        );
        match header.message_type() {
            Type::MethodReturn | Type::Error => {
                let serial = header
                    .reply_serial()
                    .ok_or_else(|| anyhow::anyhow!("D-Bus reply has no serial"))?
                    .get();
                ensure!(self.pending.remove(&serial), "unexpected D-Bus reply");
                if self.hello == Some(serial) {
                    ensure!(
                        header.message_type() == Type::MethodReturn
                            && sender == "org.freedesktop.DBus",
                        "private D-Bus Hello failed"
                    );
                    let unique = string_body(frame)?;
                    zbus::names::UniqueName::try_from(unique.as_str())?;
                    self.unique = Some(unique);
                }
            }
            Type::Signal => {
                let initial_name = self.unique.is_none()
                    && self.hello.is_some()
                    && sender == "org.freedesktop.DBus"
                    && header
                        .interface()
                        .is_some_and(|name| name.as_str() == "org.freedesktop.DBus")
                    && header
                        .member()
                        .is_some_and(|name| name.as_str() == "NameAcquired")
                    && header.destination().is_some_and(|name| {
                        string_body(frame).is_ok_and(|value| name.as_str() == value)
                    });
                ensure!(
                    initial_name
                        || header
                            .destination()
                            .is_none_or(|name| self.unique.as_deref() == Some(name.as_str())),
                    "unrelated private bus signal denied"
                );
            }
            _ => anyhow::bail!("private D-Bus message denied"),
        }
        Ok(())
    }
}
