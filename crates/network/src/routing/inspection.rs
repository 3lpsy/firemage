use super::{Mutation, Tag};
use anyhow::{Context, ensure};
use serde_json::Value;

#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub name: String,
    pub index: u32,
    pub tag: Option<Tag>,
    pub raw: Value,
}
pub(crate) struct Snapshot {
    pub links: Vec<Link>,
    pub addresses: Vec<Value>,
    pub routes: [Vec<Value>; 2],
    pub rules: [Vec<Value>; 2],
    pub tables: Vec<Value>,
    pub nft_objects: Vec<Value>,
}
fn rows(value: Value) -> anyhow::Result<Vec<Value>> {
    let rows = value
        .as_array()
        .context("network inspection must be an array")?;
    ensure!(rows.len() <= 65_536, "network inspection exceeds row limit");
    Ok(rows.clone())
}
impl Snapshot {
    pub async fn gather(mutation: &Mutation) -> anyhow::Result<Self> {
        let raw = rows(
            mutation
                .json("ip", &["-j", "-d", "-N", "link", "show"])
                .await?,
        )?;
        let links = raw
            .into_iter()
            .map(|raw| {
                let name = raw["ifname"]
                    .as_str()
                    .context("link without name")?
                    .to_owned();
                let index = raw["ifindex"]
                    .as_u64()
                    .context("link without index")?
                    .try_into()?;
                let alias = raw["ifalias"].as_str().unwrap_or_default();
                let tag = if alias.starts_with("fmtap") {
                    Some(
                        Tag::parse(alias)
                            .with_context(|| format!("invalid routing ownership on {name}"))?,
                    )
                } else {
                    None
                };
                anyhow::Ok(Link {
                    name,
                    index,
                    tag,
                    raw,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let addresses = rows(
            mutation
                .json("ip", &["-j", "-N", "address", "show"])
                .await?,
        )?;
        let mut routes: [Vec<Value>; 2] = Default::default();
        let mut rules: [Vec<Value>; 2] = Default::default();
        for (index, family) in ["-4", "-6"].into_iter().enumerate() {
            routes[index] = rows(
                mutation
                    .json("ip", &[family, "-j", "-N", "route", "show", "table", "all"])
                    .await?,
            )?;
            rules[index] = rows(
                mutation
                    .json("ip", &[family, "-j", "-N", "rule", "show"])
                    .await?,
            )?;
        }
        let nft = mutation.json("nft", &["-j", "list", "ruleset"]).await?;
        let nft = rows(nft["nftables"].clone())?;
        let tables = nft
            .iter()
            .filter_map(|row| row.get("table").cloned())
            .collect();
        Ok(Self {
            links,
            addresses,
            routes,
            rules,
            tables,
            nft_objects: nft,
        })
    }
    pub fn link(&self, name: &str) -> Option<&Link> {
        self.links.iter().find(|link| link.name == name)
    }
    pub fn table(&self, family: &str, name: &str) -> Option<&Value> {
        self.tables
            .iter()
            .find(|table| table["family"] == family && table["name"] == name)
    }
}
