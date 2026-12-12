use serde::{Deserialize, Serialize};

/// Persisted routes contain references only; credentials belong to the resolving owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OutboundRoute {
    Direct,
    Proxy { proxy: String },
}

impl<'de> Deserialize<'de> for OutboundRoute {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Empty struct variants reject extra fields, including credentials on Direct.
        #[derive(Deserialize)]
        #[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
        enum Input {
            Direct {},
            Proxy { proxy: String },
        }
        Ok(match Input::deserialize(deserializer)? {
            Input::Direct {} => Self::Direct,
            Input::Proxy { proxy } => Self::Proxy { proxy },
        })
    }
}

impl OutboundRoute {
    /// Accepts an import alias or stored ID; the caller must resolve it within its owner.
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Self::Proxy { proxy } = self {
            firemage_errors::ensure_valid!(
                !proxy.is_empty()
                    && proxy.len() <= 128
                    && proxy.trim() == proxy
                    && !proxy.chars().any(char::is_control),
                "invalid outbound proxy reference"
            );
        }
        Ok(())
    }

    pub fn is_direct(&self) -> bool {
        matches!(self, Self::Direct)
    }
}
