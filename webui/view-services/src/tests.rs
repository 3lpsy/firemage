use crate::form::{IdentityForm, ServiceForm};
use firemage_svcmap::{ServiceBackend, ServiceMonitoring, ServiceTlsTrust};
use serde_json::{Value, json};

fn form() -> ServiceForm {
    let mut form = ServiceForm::new(&Value::Null);
    form.alias = "development".into();
    form.routes[0].name = "ssh".into();
    form.routes[0].guest_port = "22".into();
    form
}
#[test]
fn raw_service_defaults_off_and_preserves_explicit_limits() {
    let mut form = form();
    let definition = form.definition().unwrap();
    assert!(!definition.enabled);
    assert_eq!(definition.monitoring, ServiceMonitoring::Off);
    form.limits["max_connections"] = 64.into();
    let row = json!({"definition":form.definition().unwrap()});
    let restored = ServiceForm::new(&row);
    assert_eq!(restored.definition().unwrap(), form.definition().unwrap());
}

#[test]
fn editing_single_line_service_lists_preserves_existing_entries() {
    let mut original = form();
    original.mode = "tls-stream".into();
    original.routes[0].hostnames = "one.example, two.example".into();
    original.identities = vec![IdentityForm {
        hostnames: original.routes[0].hostnames.clone(),
        certificate: "cert".into(),
        private_key: "key".into(),
    }];
    original.alpn = "h2, http/1.1".into();
    let row = json!({"definition":original.definition().unwrap()});
    let mut edited = ServiceForm::new(&row);
    // Text inputs strip CR/LF before an input event returns their edited value.
    let append = |value: &str, entry: &str| format!("{}, {entry}", value.replace(['\r', '\n'], ""));
    edited.routes[0].hostnames = append(&edited.routes[0].hostnames, "three.example");
    edited.identities[0].hostnames = append(&edited.identities[0].hostnames, "three.example");
    edited.alpn = append(&edited.alpn, "custom");
    let saved = serde_json::to_value(edited.definition().unwrap()).unwrap();
    let hosts = json!(["one.example", "two.example", "three.example"]);
    assert_eq!(saved["routes"][0]["hostnames"], hosts);
    assert_eq!(
        saved["listener"]["tls"]["identities"][0]["hostnames"],
        hosts
    );
    assert_eq!(
        saved["listener"]["alpn"],
        json!(["h2", "http/1.1", "custom"])
    );
}

#[test]
fn explicit_ipv6_listener_and_guest_family_survive_form_edits() {
    let mut form = form();
    form.address = "::1".into();
    form.routes[0].guest_family = "ipv6".into();
    let definition = form.definition().unwrap();
    let row = json!({"definition": definition});
    assert_eq!(row["definition"]["listener"]["bind"]["address"], "::1");
    assert_eq!(row["definition"]["routes"][0]["guest_family"], "ipv6");
    assert_eq!(ServiceForm::new(&row).definition().unwrap(), definition);
    form.routes[0].guest_family = "auto".into();
    assert!(
        serde_json::to_value(form.definition().unwrap()).unwrap()["routes"][0]["guest_family"]
            .is_null()
    );
    form.routes[0].guest_family = "unexpected".into();
    assert!(form.definition().is_err());
}
#[test]
fn https_multiple_certificates_and_backend_trust_round_trip() {
    let mut form = form();
    form.mode = "https".into();
    form.routes[0].hostnames = "app.example.com".into();
    form.routes[0].websocket = true;
    form.routes[0].transport = "ca".into();
    form.routes[0].server_name = "guest.example.com".into();
    form.routes[0].ca = "guest-ca".into();
    form.identities = vec![IdentityForm {
        hostnames: "app.example.com".into(),
        certificate: "frontend-cert".into(),
        private_key: "frontend-key".into(),
    }];
    let mut second = form.routes[0].clone();
    second.id = uuid::Uuid::new_v4().to_string();
    second.name = "preview".into();
    second.hostnames = "preview.example.com".into();
    form.routes.push(second);
    form.identities.push(IdentityForm {
        hostnames: "preview.example.com".into(),
        certificate: "preview-cert".into(),
        private_key: "preview-key".into(),
    });
    let definition = form.definition().unwrap();
    assert_eq!(definition.listener.tls().unwrap().identities.len(), 2);
    assert!(
        matches!(&definition.routes[0].backend,ServiceBackend::Tls{trust:ServiceTlsTrust::Ca{certificate},..}if certificate.secret=="guest-ca")
    );
    let restored = ServiceForm::new(&json!({"definition":definition}));
    assert_eq!(restored.definition().unwrap(), form.definition().unwrap());
}
#[test]
fn protocol_changes_drop_inapplicable_wire_options_without_losing_draft() {
    let mut form = form();
    form.mode = "http".into();
    form.routes[0].hostnames = "app.example.com".into();
    form.routes[0].websocket = true;
    form.routes[0].transport = "insecure".into();
    form.routes[0].server_name = "guest.example.com".into();
    form.mode = "udp".into();
    let udp = form.definition().unwrap();
    assert!(udp.routes[0].hostnames.is_empty());
    assert!(!udp.routes[0].websocket);
    assert_eq!(udp.routes[0].backend, ServiceBackend::Plain);
    form.mode = "http".into();
    let http = form.definition().unwrap();
    assert!(http.routes[0].websocket);
    assert_eq!(http.routes[0].hostnames, vec!["app.example.com"]);
    assert!(matches!(
        http.routes[0].backend,
        ServiceBackend::Tls {
            trust: ServiceTlsTrust::Insecure,
            ..
        }
    ));
}
#[test]
fn invalid_input_and_duplicate_attachments_fail_before_save() {
    let mut form = form();
    form.port = "0".into();
    assert!(form.definition().is_err());
    form.port = "65536".into();
    assert!(form.definition().is_err());
    form.port = "8080".into();
    form.address = "localhost".into();
    assert!(form.definition().is_err());
    let attachment = firemage_svcmap::ServiceAttachment {
        service_map_id: uuid::Uuid::new_v4().to_string(),
        route_id: uuid::Uuid::new_v4().to_string(),
    };
    let mut spec = json!({"name":"test","mounts":[]});
    crate::apply(&mut spec, std::slice::from_ref(&attachment)).unwrap();
    assert_eq!(crate::from_spec(&spec), vec![attachment.clone()]);
    assert!(crate::apply(&mut spec, &[attachment.clone(), attachment]).is_err());
}
#[test]
fn traffic_filters_keep_run_scope_and_encode_values() {
    let query =
        crate::traffic::event_query(Some("vm"), Some("run"), "route", "websocket", "closed");
    assert_eq!(
        query,
        "limit=100&vm=vm&run=run&route=route&protocol=websocket&state=closed"
    );
    assert_eq!(
        crate::traffic::event_query(None, None, "a&b", "", ""),
        "limit=100&route=a%26b"
    );
}

#[test]
fn all_guest_trust_modes_keep_their_configuration_on_edit() {
    for trust in [
        "system",
        "ca",
        "certificate-pin",
        "public-key-pin",
        "insecure",
    ] {
        let mut form = form();
        form.routes[0].transport = trust.into();
        form.routes[0].server_name = "guest.example.com".into();
        form.routes[0].ca = "private-ca".into();
        form.routes[0].pin = "a".repeat(64);
        let definition = form.definition().unwrap();
        let round_trip = ServiceForm::new(&json!({"definition":definition}));
        assert_eq!(round_trip.definition().unwrap(), form.definition().unwrap());
    }
}

#[test]
fn frontend_modes_keep_route_ids_and_normalize_hosts() {
    for mode in [
        "tcp",
        "udp",
        "tls-passthrough",
        "tls-stream",
        "http",
        "https",
    ] {
        let mut form = form();
        form.mode = mode.into();
        form.routes[0].hostnames = "App.Example.COM".into();
        form.identities = vec![IdentityForm {
            hostnames: "App.Example.COM".into(),
            certificate: "cert".into(),
            private_key: "key".into(),
        }];
        let definition = form.definition().unwrap();
        assert_eq!(definition.routes[0].id, form.routes[0].id);
        if definition.listener.is_hostname_routed() {
            assert_eq!(definition.routes[0].hostnames, vec!["app.example.com"]);
        }
        assert_eq!(
            ServiceForm::new(&json!({"definition":definition}))
                .definition()
                .unwrap(),
            definition
        );
    }
}

#[test]
fn section_summaries_and_index_follow_the_listener() {
    let mut form = form();
    assert_eq!(
        form.listener_summary(),
        "Raw TCP · 127.0.0.1:8080 · Disabled"
    );
    assert!(!form.sections().contains(&crate::sections::TLS));
    assert_eq!(form.routes_summary(), "1 route");
    assert_eq!(form.monitoring_summary(), "Off");
    assert_eq!(form.limits_summary(), "Defaults");
    form.enabled = true;
    form.mode = "https".into();
    form.address = "::1".into();
    form.port = "8443".into();
    form.monitoring = true;
    form.limits["max_connections"] = 64.into();
    assert_eq!(form.listener_summary(), "HTTPS routing · [::1]:8443");
    assert_eq!(form.sections()[1], crate::sections::TLS);
    assert_eq!(form.tls_summary(), "1 certificate");
    assert_eq!(form.monitoring_summary(), "Metadata");
    assert_eq!(form.limits_summary(), "Custom");
}
