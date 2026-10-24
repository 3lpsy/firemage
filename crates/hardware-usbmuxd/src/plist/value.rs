use anyhow::{Result, bail};
use base64::Engine;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq)]
pub enum Value {
    Dict(BTreeMap<String, Value>),
    Array(Vec<Value>),
    String(String),
    Integer(u64),
    Boolean(bool),
    Data(Vec<u8>),
}
impl Value {
    pub fn dict<const N: usize>(items: [(&str, Value); N]) -> Self {
        Self::Dict(
            items
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }
    pub fn as_dict(&self) -> Result<&BTreeMap<String, Value>> {
        match self {
            Self::Dict(value) => Ok(value),
            _ => bail!("expected plist dictionary"),
        }
    }
    pub fn string(&self) -> Result<&str> {
        match self {
            Self::String(value) => Ok(value),
            _ => bail!("expected plist string"),
        }
    }
    pub fn integer(&self) -> Result<u64> {
        match self {
            Self::Integer(value) => Ok(*value),
            _ => bail!("expected plist integer"),
        }
    }
    pub fn get(&self, key: &str) -> Result<&Value> {
        self.as_dict()?
            .get(key)
            .ok_or_else(|| anyhow::anyhow!("missing plist field"))
    }
    pub fn xml(&self) -> Vec<u8> {
        let mut text =
            String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\">");
        self.append(&mut text);
        text.push_str("</plist>");
        text.into_bytes()
    }
    fn append(&self, out: &mut String) {
        match self {
            Self::Dict(values) => {
                out.push_str("<dict>");
                for (key, value) in values {
                    out.push_str("<key>");
                    out.push_str(&quick_xml::escape::escape(key));
                    out.push_str("</key>");
                    value.append(out);
                }
                out.push_str("</dict>");
            }
            Self::Array(values) => {
                out.push_str("<array>");
                for value in values {
                    value.append(out);
                }
                out.push_str("</array>");
            }
            Self::String(value) => {
                out.push_str("<string>");
                out.push_str(&quick_xml::escape::escape(value));
                out.push_str("</string>");
            }
            Self::Integer(value) => {
                out.push_str("<integer>");
                out.push_str(&value.to_string());
                out.push_str("</integer>");
            }
            Self::Boolean(value) => out.push_str(if *value { "<true/>" } else { "<false/>" }),
            Self::Data(value) => {
                out.push_str("<data>");
                out.push_str(&base64::engine::general_purpose::STANDARD.encode(value));
                out.push_str("</data>");
            }
        }
    }
}
