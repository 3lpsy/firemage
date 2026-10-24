use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum BluetoothRequest {
    Objects,
    Discover {
        adapter: String,
        enabled: bool,
    },
    SetDiscoveryFilter {
        adapter: String,
        filter: DiscoveryFilter,
    },
    Connect {
        device: String,
    },
    Disconnect {
        device: String,
    },
    Read {
        object: String,
        offset: u16,
    },
    Write {
        object: String,
        offset: u16,
        kind: WriteKind,
        value: Vec<u8>,
    },
    Notify {
        object: String,
        enabled: bool,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteKind {
    Request,
    Command,
    Reliable,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryFilter {
    pub uuids: Vec<String>,
    pub rssi: Option<i16>,
    pub pathloss: Option<u16>,
    pub duplicate_data: bool,
}
impl DiscoveryFilter {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.uuids.len() <= 32 && self.rssi.is_none_or(|rssi| (-127..=20).contains(&rssi)),
            "invalid Bluetooth discovery filter"
        );
        for uuid in &self.uuids {
            anyhow::ensure!(
                uuid.len() == 36
                    && uuid
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| if [8, 13, 18, 23].contains(&i) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }),
                "invalid Bluetooth service UUID"
            );
        }
        Ok(())
    }
}
