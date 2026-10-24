use std::collections::BTreeMap;

/// Expectations captured by manifest preflight and checked atomically at publication.
#[derive(Clone, Debug, Default)]
pub struct CredentialPins {
    pub identities: BTreeMap<String, String>,
    pub trusts: BTreeMap<String, u64>,
}
