use super::model::KeyDraft;
use crate::{CredentialPicker, upload::MaterialFile};
use dioxus::prelude::*;

#[component]
pub fn KeyFields(mut draft: Signal<KeyDraft>, rotating: bool, busy: bool) -> Element {
    let admin = firemage_webui_provider_auth::use_auth().is_admin();
    rsx! {
        label { class: "field", span { "Alias" } input { required: true, value: draft.read().alias.clone(), disabled: busy || rotating,
            oninput: move |event| draft.write().alias = event.value() } }
        label { class: "field", span { "Description" } input { value: draft.read().description.clone(), disabled: busy,
            oninput: move |event| draft.write().description = event.value() } }
        label { class: "field", span { "Use" }
            select { value: draft.read().purpose.clone(), disabled: busy || rotating, onchange: move |event| {
                let mut draft = draft.write(); draft.purpose = event.value();
                draft.certificate.clear(); draft.certificate_asset.clear(); draft.csr_subject.clear();
                if draft.purpose == "https_client" { draft.algorithm = "ecdsa_p256".into(); }
            },
                option { value: "ssh_auth", selected: draft.read().purpose == "ssh_auth", "SSH authentication" }
                option { value: "git_signing", selected: draft.read().purpose == "git_signing", "Git signing" }
                option { value: "https_client", selected: draft.read().purpose == "https_client", "HTTPS client certificate" }
            }
        }
        label { class: "field", span { "Key material" }
            select { value: draft.read().source.clone(), disabled: busy, onchange: move |event| {
                let mut draft = draft.write(); draft.source = event.value(); draft.key.clear(); draft.passphrase.clear(); draft.secret.clear();
            },
                option { value: "upload", selected: draft.read().source == "upload", "Upload a key" }
                if admin { option { value: "secret", selected: draft.read().source == "secret", "Import an existing secret" } }
                option { value: "generate", selected: draft.read().source == "generate", "Generate on the host" }
            }
        }
        if draft.read().source == "generate" {
            label { class: "field", span { "Algorithm" }
                select { value: draft.read().algorithm.clone(), disabled: busy, onchange: move |event| draft.write().algorithm = event.value(),
                    option { value: "ed25519", selected: draft.read().algorithm == "ed25519", "Ed25519" } option { value: "rsa3072", selected: draft.read().algorithm == "rsa3072", "RSA 3072" }
                    option { value: "rsa4096", selected: draft.read().algorithm == "rsa4096", "RSA 4096" } option { value: "ecdsa_p256", selected: draft.read().algorithm == "ecdsa_p256", "ECDSA P-256" }
                    option { value: "ecdsa_p384", selected: draft.read().algorithm == "ecdsa_p384", "ECDSA P-384" } if draft.read().purpose != "https_client" { option { value: "ecdsa_p521", selected: draft.read().algorithm == "ecdsa_p521", "ECDSA P-521" } }
                }
            }
            if draft.read().purpose == "https_client" {
                label { class: "field", span { "Certificate common name" } input { required: true, placeholder: "agent", disabled: busy,
                    value: draft.read().csr_subject.clone(), oninput: move |event| draft.write().csr_subject = event.value() } }
                p { class: "small muted", "Download the CSR after creation. Import the issued certificate to activate HTTPS access." }
            }
        } else {
            if draft.read().source == "secret" && admin {
                CredentialPicker { id: "identity-secret", label: "Private key secret", endpoint: "/v1/secrets/page", value: draft.read().secret.clone(),
                    disabled: busy, required: true, onchange: move |value| draft.write().secret = value }
                p { class: "small muted", "Import creates protected key material. The original secret and its existing uses remain separate." }
            } else {
                MaterialFile { key: "private-{draft.read().source}", label: "Private key file", disabled: busy, onchange: move |value| draft.write().key = value }
                p { class: "small muted", "OpenSSH, PEM, DER or PKCS#12, up to 1 MiB." }
            }
            label { class: "field", span { "Key passphrase" }
                input { r#type: "password", autocomplete: "off", disabled: busy, value: draft.read().passphrase.clone(),
                    oninput: move |event| draft.write().passphrase = event.value() }
            }
        }
        if draft.read().purpose != "git_signing" {
            MaterialFile { label: "Public certificate file (optional)", disabled: busy, onchange: move |value| {
                let mut draft = draft.write(); draft.certificate = value; draft.certificate_asset.clear();
            } }
            CredentialPicker { id: "identity-certificate", label: "Or public certificate asset", endpoint: "/v1/assets/page", disabled: busy,
                value: draft.read().certificate_asset.clone(), onchange: move |value| {
                    let mut draft = draft.write(); draft.certificate_asset = value; draft.certificate.clear();
                } }
        }
        label { class: "check", input { r#type: "checkbox", checked: draft.read().manual && draft.read().source != "generate",
            disabled: busy || draft.read().source == "generate", onchange: move |event| draft.write().manual = event.checked() }
            "Require manual unlock for each VM"
        }
        p { class: "small muted", if draft.read().manual && draft.read().source != "generate" {
            "An encrypted imported key is required. Restarted credential workers relock."
        } else { "Firemage encrypts the key in its vault and discards the import passphrase." } }
    }
}
