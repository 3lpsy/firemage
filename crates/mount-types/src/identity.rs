/// Tree identities are short printable tokens; anything else is rejected.
pub fn is_tree_identity(identity: &str) -> bool {
    (1..=128).contains(&identity.len())
        && identity
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}
