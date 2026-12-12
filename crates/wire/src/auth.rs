use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Login {
    pub username: String,
    pub password: String,
}
#[derive(Serialize, Deserialize)]
pub struct Token {
    pub token: String,
    pub expires_at: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateApiToken {
    pub name: String,
    pub expires_at: i64,
    #[serde(default)]
    pub scope: ApiTokenScope,
}
#[derive(Serialize, Deserialize)]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub expires_at: i64,
    #[serde(default)]
    pub scope: ApiTokenScope,
    /// True for the token that authenticated the listing, the one `POST /v1/apitokens/rotate`
    /// would replace.
    #[serde(default)]
    pub current: bool,
}
/// A minted API token: the value is shown once, with the id that revokes it.
#[derive(Serialize, Deserialize)]
pub struct CreatedApiToken {
    pub id: String,
    pub token: String,
    pub expires_at: i64,
    pub scope: ApiTokenScope,
}
/// What a credential may call. `provision` admits only the declarative configuration routes,
/// so automation can converge a host without shell, file or user access.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiTokenScope {
    #[default]
    Full,
    Provision,
}
impl ApiTokenScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Provision => "provision",
        }
    }
    /// A stored scope; an unknown value is refused rather than widened.
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "full" => Ok(Self::Full),
            "provision" => Ok(Self::Provision),
            _ => anyhow::bail!("unknown token scope"),
        }
    }
    /// True when a credential of scope `parent` may mint a token of this scope.
    pub fn is_within(self, parent: Self) -> bool {
        parent == Self::Full || self == parent
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUser {
    pub username: String,
    pub password: Option<String>,
    #[serde(default)]
    pub admin: bool,
    pub oidc_subject: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub oidc_subject: Option<String>,
    #[serde(default)]
    pub oidc_issuer: Option<String>,
    pub id: String,
    pub username: String,
    pub admin: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUser {
    pub username: String,
    pub admin: bool,
    pub disabled: bool,
    pub password: Option<String>,
    /// Remove the stored password; refused with `password` or when no sign-in would remain.
    #[serde(default)]
    pub clear_password: bool,
    pub oidc_subject: Option<String>,
    #[serde(default)]
    pub clear_oidc: bool,
}
