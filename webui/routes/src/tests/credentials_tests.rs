use super::*;

#[test]
fn old_detail_links_keep_their_selection() {
    for (old, canonical) in [
        ("#secrets", "#credentials/secrets"),
        (
            "#secrets/secrets/providers",
            "#credentials/secrets/providers",
        ),
        ("#/secrets/providers/abc", "#credentials/providers/abc"),
        ("credentials/keys/abc", "#credentials/keys/abc"),
    ] {
        assert_eq!(CredentialsPath::parse(old).fragment(), canonical);
    }
}

#[test]
fn member_cannot_open_admin_catalogs_through_old_or_new_links() {
    for path in [
        "secrets",
        "secrets/secrets/key",
        "credentials/secrets/key",
        "secrets/providers/p",
        "credentials/providers/p",
    ] {
        let route = CredentialsPath::parse(path);
        assert!(!route.tab.is_visible_to(false));
        assert!(route.tab.is_visible_to(true));
    }
    for tab in [
        CredentialsTab::Keys,
        CredentialsTab::Trust,
        CredentialsTab::Activity,
    ] {
        assert!(tab.is_visible_to(false));
    }
}
