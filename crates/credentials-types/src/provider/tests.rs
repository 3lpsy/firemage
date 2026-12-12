use super::*;
#[test]
fn metadata_does_not_admit_urls_or_dns_from_guests() {
    for endpoint in [
        "http://example.com",
        "http://127.0.0.1",
        "http://169.254.169.254/evil",
        "http://169.254.169.254@evil.test",
        "https://169.254.169.254",
    ] {
        assert!(
            MetadataProfile {
                connection: firemage_outbound_types::OutboundConnection {
                    route: firemage_outbound_types::OutboundRoute::Direct,
                    dns: None
                },
                endpoint: endpoint.into(),
                allow_loopback: false
            }
            .ensure_valid()
            .is_err()
        );
    }
    assert!(MetadataProfile::default().ensure_valid().is_ok());
}
