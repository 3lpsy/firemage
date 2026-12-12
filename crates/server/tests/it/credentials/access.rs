use super::fixture::{Fixture, body_value, send};
use axum::http::StatusCode;
use serde_json::{Value, json};

#[tokio::test]
async fn credentials_are_owner_scoped_even_for_administrators() {
    let f = Fixture::new().await;
    for path in [
        "/v1/identities".into(),
        format!("/v1/identities/{}", f.key),
        "/v1/identities/page".into(),
        "/v1/server-trust/page".into(),
        "/v1/identity-events/page".into(),
    ] {
        assert_eq!(
            f.request("GET", &path, None, Value::Null).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, page) = f
        .request(
            "GET",
            "/v1/identities/page",
            Some(&f.owner_token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["alias"], "signing");
    assert!(!page.to_string().contains("protected-material"));
    assert!(page["items"][0].get("ciphertext").is_none());
    for path in [
        format!("/v1/identities/{}", f.key),
        format!("/v1/identities/{}/usage", f.key),
    ] {
        assert_eq!(
            f.request("GET", &path, Some(&f.other_token), Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    // An administrator sees the VM itself, so its credential tab explains rather than 404s.
    let bindings = format!("/v1/vms/{}/identities", f.vm);
    let (status, body) = f
        .request("GET", &bindings, Some(&f.other_token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"],
        "credential access for this VM is managed by its owner"
    );
    assert!(!body.to_string().contains("signing"));
    let missing = "/v1/vms/22222222-2222-4222-8222-222222222222/identities";
    for token in [&f.owner_token, &f.other_token] {
        assert_eq!(
            f.request("GET", missing, Some(token), Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let (_, page) = f
        .request(
            "GET",
            "/v1/identities/page",
            Some(&f.other_token),
            Value::Null,
        )
        .await;
    assert_eq!(page["total"], 0);
    for path in ["/v1/secrets/page", "/v1/credential-providers"] {
        assert_eq!(
            f.request("GET", path, Some(&f.owner_token), Value::Null)
                .await
                .0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}

#[tokio::test]
async fn owners_can_grant_and_revoke_but_cannot_modify_key_catalogs() {
    let f = Fixture::new().await;
    let binding =
        json!({"identity_id":f.key,"alias":"git","purpose":"git_signing","configure_git":true});
    let path = format!("/v1/vms/{}/identities", f.vm);
    let (status, first) = f
        .request(
            "PUT",
            &path,
            Some(&f.owner_token),
            json!({"revision":0,"bindings":[binding.clone()]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["bindings"][0]["identity_id"], f.key);
    assert_eq!(
        f.request(
            "PUT",
            &path,
            Some(&f.other_token),
            json!({"revision":1,"bindings":[]})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request(
            "PUT",
            &path,
            Some(&f.owner_token),
            json!({"revision":0,"bindings":[]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        f.request(
            "PUT",
            &path,
            Some(&f.owner_token),
            json!({"revision":1,"bindings":[]})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, empty) = f
        .request("GET", &path, Some(&f.owner_token), Value::Null)
        .await;
    assert!(empty["bindings"].as_array().unwrap().is_empty());
    let key_path = format!("/v1/identities/{}", f.key);
    assert_eq!(
        f.request(
            "PATCH",
            &key_path,
            Some(&f.owner_token),
            json!({"generation":1,"alias":"new","description":"","enabled":false})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request("DELETE", &key_path, Some(&f.owner_token), Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.request(
            "POST",
            &format!("{key_path}/lock"),
            Some(&f.owner_token),
            json!({"vm_ids":[]})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn sensitive_payload_errors_are_bounded_and_do_not_echo_material() {
    let f = Fixture::new().await;
    let headers = [("authorization", format!("Bearer {}", f.other_token))];
    let marker = "SECRET-KEY-MATERIAL-123";
    let response = send(
        &f.router,
        "POST",
        "/v1/identities/import",
        &headers,
        format!("{{\"purpose\":\"{marker}\"}}"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!body_value(response).await.to_string().contains(marker));
    let response = send(
        &f.router,
        "POST",
        "/v1/identities/import",
        &headers,
        "x".repeat(4 * 1024 * 1024 + 1),
    )
    .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn maximum_username_policy_edit_preserves_both_audit_snapshots() {
    use firemage_wire::*;
    let f = Fixture::new().await;
    let key = "44444444-4444-4444-8444-444444444444";
    let metadata = IdentityRevision {
        revision: 1,
        format_version: 1,
        algorithm: "ed25519".into(),
        fingerprint: "SHA256:ssh".into(),
        public_key_digest: "SHA256:ssh".into(),
        unlock_mode: UnlockMode::Managed,
        created_at: 0,
        certificate: None,
        public_material: vec![],
    };
    firemage_queries::insert_managed_identity(
        &f.runtime.db,
        &f.owner,
        firemage_queries::NewManagedIdentity {
            id: key,
            alias: "ssh",
            description: "",
            purpose: IdentityPurpose::SshAuth,
            metadata: &metadata,
            ciphertext: "fixture".into(),
        },
    )
    .await
    .unwrap();
    let trust = f
        .runtime
        .create_server_trust(
            &f.owner,
            TrustInput {
                alias: "server".into(),
                description: String::new(),
                public_material_base64: None,
                configuration: TrustConfiguration::Ssh {
                    connection: Some(OutboundConnection::direct()),
                    host: "example.test".into(),
                    port: 22,
                    mode: SshTrustMode::Tofu,
                    upstream_proxy_id: None,
                },
            },
        )
        .await
        .unwrap();
    let path = format!("/v1/vms/{}/identities", f.vm);
    for (revision, prefix) in [(0, 'a'), (1, 'b')] {
        let users = (0..32)
            .map(|i| format!("{}{:02}", prefix.to_string().repeat(62), i))
            .collect::<Vec<_>>();
        let input = json!({"revision":revision,"bindings":[{"identity_id":key,"alias":"ssh","purpose":"ssh_auth","ssh":{"trust_id":trust.id,"remote_users":users}}]});
        let (status, body) = f.request("PUT", &path, Some(&f.owner_token), input).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["revision"], revision + 1);
    }
    let (_, page) = f
        .request(
            "GET",
            "/v1/identity-events/page",
            Some(&f.owner_token),
            Value::Null,
        )
        .await;
    let event = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| {
            event["message"]
                .as_str()
                .unwrap_or_default()
                .contains("policy revision 2")
        })
        .unwrap();
    let message = event["message"].as_str().unwrap();
    assert!(message.contains(&format!("{}31", "a".repeat(62))));
    assert!(message.contains(&format!("{}31", "b".repeat(62))));
    assert!(message.len() <= 8192);
}
