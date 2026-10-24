use crate::{BluetoothObject, BluetoothObjectKind};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn xml(
    path: &str,
    objects: &BTreeMap<String, BluetoothObject>,
) -> anyhow::Result<String> {
    let prefix = if path == "/" {
        "/".to_owned()
    } else {
        format!("{path}/")
    };
    let children: BTreeSet<_> = objects
        .keys()
        .filter_map(|name| {
            name.strip_prefix(&prefix)
                .and_then(|suffix| suffix.split('/').next())
        })
        .collect();
    anyhow::ensure!(
        path == "/" || objects.contains_key(path) || !children.is_empty(),
        "Bluetooth object unavailable"
    );
    let mut xml = String::from(
        "<node><interface name=\"org.freedesktop.DBus.Introspectable\"><method name=\"Introspect\"><arg type=\"s\" direction=\"out\"/></method></interface><interface name=\"org.freedesktop.DBus.Peer\"><method name=\"Ping\"/><method name=\"GetMachineId\"><arg type=\"s\" direction=\"out\"/></method></interface>",
    );
    if path == "/" {
        xml.push_str("<interface name=\"org.freedesktop.DBus.ObjectManager\"><method name=\"GetManagedObjects\"><arg type=\"a{oa{sa{sv}}}\" direction=\"out\"/></method><signal name=\"InterfacesAdded\"><arg type=\"o\"/><arg type=\"a{sa{sv}}\"/></signal><signal name=\"InterfacesRemoved\"><arg type=\"o\"/><arg type=\"as\"/></signal></interface>");
    }
    if let Some(object) = objects.get(path) {
        xml.push_str("<interface name=\"org.freedesktop.DBus.Properties\"><method name=\"Get\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method><method name=\"GetAll\"><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"out\"/></method><signal name=\"PropertiesChanged\"><arg type=\"s\"/><arg type=\"a{sv}\"/><arg type=\"as\"/></signal></interface>");
        xml.push_str(&format!("<interface name=\"{}\">", object.kind.interface()));
        for (name, value) in &object.properties {
            xml.push_str(&format!(
                "<property name=\"{name}\" type=\"{}\" access=\"read\"/>",
                value.signature()
            ));
        }
        match object.kind {
            BluetoothObjectKind::Adapter => xml.push_str("<method name=\"StartDiscovery\"/><method name=\"StopDiscovery\"/><method name=\"SetDiscoveryFilter\"><arg type=\"a{sv}\" direction=\"in\"/></method><method name=\"GetDiscoveryFilters\"><arg type=\"as\" direction=\"out\"/></method>"),
            BluetoothObjectKind::Device => xml.push_str("<method name=\"Connect\"/><method name=\"Disconnect\"/>"),
            BluetoothObjectKind::Characteristic | BluetoothObjectKind::Descriptor => {
                xml.push_str("<method name=\"ReadValue\"><arg type=\"a{sv}\" direction=\"in\"/><arg type=\"ay\" direction=\"out\"/></method><method name=\"WriteValue\"><arg type=\"ay\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"in\"/></method>");
                if object.kind == BluetoothObjectKind::Characteristic { xml.push_str("<method name=\"StartNotify\"/><method name=\"StopNotify\"/>"); }
            }
            BluetoothObjectKind::Service => {},
        }
        xml.push_str("</interface>");
    }
    for child in children {
        xml.push_str(&format!("<node name=\"{child}\"/>"));
    }
    xml.push_str("</node>");
    Ok(xml)
}
