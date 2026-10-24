use super::context::{Installation, RoutingContext};
use anyhow::{Context, ensure};
use firemage_network_types::{GuestGateway, NetworkIdentity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Creating,
    Adopting,
    Active,
    Fencing,
    Fenced,
    Removing,
}
impl Phase {
    fn encode(self) -> &'static str {
        match self {
            Self::Creating => "c",
            Self::Adopting => "l",
            Self::Active => "a",
            Self::Fencing => "f",
            Self::Fenced => "x",
            Self::Removing => "r",
        }
    }
    fn parse(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "c" => Self::Creating,
            "l" => Self::Adopting,
            "a" => Self::Active,
            "f" => Self::Fencing,
            "x" => Self::Fenced,
            "r" => Self::Removing,
            _ => anyhow::bail!("unknown routing ownership phase"),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableOwner {
    pub id: uuid::Uuid,
    pub context: RoutingContext,
}
impl TableOwner {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        let fields = value.split('|').collect::<Vec<_>>();
        ensure!(
            value.len() <= 255 && fields.len() == 5 && fields[0] == "fmvm1",
            "unknown firewall ownership comment"
        );
        let (device, inode) = fields[2]
            .split_once(':')
            .context("invalid installation identity")?;
        let table = fields[3].parse()?;
        let priority = fields[4].parse()?;
        ensure!(
            !matches!(table, 0 | 253 | 254 | 255) && (1..=32_765).contains(&priority),
            "invalid firewall routing tuple"
        );
        Ok(Self {
            id: uuid::Uuid::parse_str(fields[1])?,
            context: RoutingContext {
                table,
                priority,
                installation: Installation {
                    device: u64::from_str_radix(device, 16)?,
                    inode: u64::from_str_radix(inode, 16)?,
                },
            },
        })
    }
    pub fn comment(&self) -> String {
        format!(
            "fmvm1|{}|{:x}:{:x}|{}|{}",
            self.id,
            self.context.installation.device,
            self.context.installation.inode,
            self.context.table,
            self.context.priority
        )
    }
    pub fn is_owner(&self, context: &RoutingContext, id: &str) -> bool {
        uuid::Uuid::parse_str(id).is_ok_and(|id| id == self.id)
            && self.context.installation == context.installation
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tag {
    pub id: uuid::Uuid,
    pub context: RoutingContext,
    pub identity: NetworkIdentity,
    pub phase: Phase,
}
impl Tag {
    pub fn new(
        id: &str,
        context: &RoutingContext,
        identity: NetworkIdentity,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            id: uuid::Uuid::parse_str(id)?,
            context: context.clone(),
            identity,
            phase: Phase::Creating,
        })
    }
    pub fn encode(&self) -> anyhow::Result<String> {
        let addresses = self
            .identity
            .pairs()
            .iter()
            .map(|pair| format!("{},{}", pair.guest(), pair.gateway()))
            .collect::<Vec<_>>()
            .join(";");
        let value = format!(
            "fmtap1|{}|{:x}:{:x}|{}|{}|{}|{addresses}",
            self.id,
            self.context.installation.device,
            self.context.installation.inode,
            self.context.table,
            self.context.priority,
            self.phase.encode()
        );
        ensure!(
            value.len() <= 255,
            "routing ownership alias exceeds 255 bytes"
        );
        Ok(value)
    }
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        ensure!(value.len() <= 255, "oversized routing ownership alias");
        let fields = value.split('|').collect::<Vec<_>>();
        ensure!(
            fields.len() == 7 && fields[0] == "fmtap1",
            "unknown routing ownership alias"
        );
        let (device, inode) = fields[2]
            .split_once(':')
            .context("invalid installation identity")?;
        let table = fields[3].parse()?;
        let priority = fields[4].parse()?;
        ensure!(
            !matches!(table, 0 | 253 | 254 | 255) && (1..=32_765).contains(&priority),
            "invalid owned routing tuple"
        );
        let identity = fields[6]
            .split(';')
            .map(|item| {
                let (guest, gateway) =
                    item.split_once(',').context("invalid owned address pair")?;
                GuestGateway::new(guest.parse()?, gateway.parse()?)
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            id: uuid::Uuid::parse_str(fields[1])?,
            context: RoutingContext {
                table,
                priority,
                installation: Installation {
                    device: u64::from_str_radix(device, 16)?,
                    inode: u64::from_str_radix(inode, 16)?,
                },
            },
            identity: NetworkIdentity::new(identity)?,
            phase: Phase::parse(fields[5])?,
        })
    }
    pub fn table_owner(&self) -> TableOwner {
        TableOwner {
            id: self.id,
            context: self.context.clone(),
        }
    }
    pub fn table_comment(&self) -> String {
        self.table_owner().comment()
    }
    pub fn is_owner(&self, context: &RoutingContext, id: &str) -> bool {
        uuid::Uuid::parse_str(id).is_ok_and(|id| id == self.id)
            && self.context.installation == context.installation
    }
}
