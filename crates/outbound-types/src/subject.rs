/// A grant's owner: a canonical user ID, or a username matched byte for byte at each use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantOwner {
    Id(String),
    Username(String),
}

/// A grant's proxy: a canonical proxy ID, or the owner's proxy alias matched at each use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantProxy {
    Id(String),
    Alias(String),
}

/// The owner a matching site read from its rows.
#[derive(Clone, Copy, Debug)]
pub struct OwnerRef<'a> {
    pub id: &'a str,
    pub username: &'a str,
}

/// A proxy row of that owner, as the matching site read it.
#[derive(Clone, Copy, Debug)]
pub struct ProxyRef<'a> {
    pub id: &'a str,
    pub alias: &'a str,
}

impl GrantOwner {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Id(id) => Some(id),
            Self::Username(_) => None,
        }
    }

    pub fn is_owner(&self, owner: &OwnerRef) -> bool {
        match self {
            Self::Id(id) => id == owner.id,
            Self::Username(username) => username == owner.username,
        }
    }
}

impl GrantProxy {
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Id(id) => Some(id),
            Self::Alias(_) => None,
        }
    }

    pub fn is_proxy(&self, proxy: &ProxyRef) -> bool {
        match self {
            Self::Id(id) => id == proxy.id,
            Self::Alias(alias) => alias == proxy.alias,
        }
    }
}

/// The mutually exclusive subject keys every host grant spells the same way in TOML and JSON.
#[derive(Debug, Default)]
pub struct SubjectFields {
    pub owner: Option<String>,
    pub owner_username: Option<String>,
    pub proxy: Option<String>,
    pub proxy_alias: Option<String>,
}

impl SubjectFields {
    pub fn into_subject(self) -> Result<(GrantOwner, GrantProxy), String> {
        let owner = match (self.owner, self.owner_username) {
            (Some(id), None) => GrantOwner::Id(id),
            (None, Some(username)) => GrantOwner::Username(username),
            _ => return Err("a grant requires exactly one of owner or owner_username".into()),
        };
        let proxy = match (self.proxy, self.proxy_alias) {
            (Some(id), None) => GrantProxy::Id(id),
            (None, Some(alias)) => GrantProxy::Alias(alias),
            _ => return Err("a grant requires exactly one of proxy or proxy_alias".into()),
        };
        Ok((owner, proxy))
    }

    pub fn from_subject(owner: GrantOwner, proxy: GrantProxy) -> Self {
        let mut fields = Self::default();
        match owner {
            GrantOwner::Id(id) => fields.owner = Some(id),
            GrantOwner::Username(username) => fields.owner_username = Some(username),
        }
        match proxy {
            GrantProxy::Id(id) => fields.proxy = Some(id),
            GrantProxy::Alias(alias) => fields.proxy_alias = Some(alias),
        }
        fields
    }
}
