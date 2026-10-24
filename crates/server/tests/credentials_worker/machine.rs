use super::{certificates::Authority, fixture::Fixture, vm::Process};
use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_wire::*;
use serde_json::json;
use std::{
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
    time::Duration,
};

impl Fixture {
    pub async fn machine(
        &mut self,
        user: usize,
        identity: &ManagedIdentity,
        ca: &Authority,
        origin: u16,
    ) -> anyhow::Result<Machine> {
        let trust = self.api(user, "POST", "/v1/server-trust", json!({
            "alias":"fixture-root","configuration":{"kind":"tls","roots_mode":"provided_only"},
            "public_material_base64":STANDARD.encode(ca.certificate.to_pem()?)
        })).await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let proxy_port = listener.local_addr()?.port();
        drop(listener);
        let policy: EgressPolicy = serde_json::from_value(
            json!({"http":{"port":proxy_port,"rules":[{
                "scheme":"https","host":"127.0.0.1","port":origin,"methods":["GET"],"path_prefix":"/",
                "allowed_ips":["127.0.0.1/32"],"upstream":{"mode":"direct"},
                "client_identity":{"identity_id":identity.id,"server_trust_id":trust["id"]}
            }]}}),
        )?;
        let owner = &self.users[user].id;
        let name = format!("fixture-{user}");
        let network = firemage_queries::insert_network(&self.runtime.db, owner, &name, json!({"name":name,"subnet":format!("198.19.{}.0/24",81+user),"gateway":format!("198.19.{}.1",81+user),"policy":{"mode":"firemage-only"}}).to_string()).await?;
        let socket = self.directory.path().join(format!("vm-{user}.sock"));
        let process = Process::launch(&socket).await?;
        let spec: VmSpec = serde_json::from_value(
            json!({"name":"agent","network":{"network":network.id,"address":format!("198.19.{}.2",81+user),"mac":"02:00:00:00:00:02"},"egress":policy}),
        )?;
        let vm = firemage_queries::insert_vm(
            &self.runtime.db,
            owner,
            "agent",
            serde_json::to_string(&spec)?,
            socket.display().to_string(),
        )
        .await?;
        self.api(user, "PUT", &format!("/v1/vms/{}/identities", vm.id), json!({"revision":0,"bindings":[{"identity_id":identity.id,"alias":"client","purpose":"https_client"}]})).await?;
        firemage_queries::set_process(&self.runtime.db, &vm.id, process.pid(), process.start()?)
            .await?;
        let current = firemage_queries::vm(&self.runtime.db, owner, &vm.id).await?;
        firemage_queries::set_vm_state(
            &self.runtime.db,
            current,
            "running",
            None,
            Some(process.pid()),
        )
        .await?;
        self.processes.push(process);
        self.runtime.activate_services().await?;
        let guest = Ipv4Addr::new(127, 0, 0, 2 + user as u8);
        self.runtime
            .egress()
            .await?
            .register(
                &vm.id,
                guest,
                Ipv4Addr::LOCALHOST,
                policy,
                Arc::new(self.runtime.secrets().await?.scoped(owner.clone())),
            )
            .await?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!(
                "http://127.0.0.1:{proxy_port}"
            ))?)
            .local_address(IpAddr::V4(guest))
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(20))
            .build()?;
        Ok(Machine {
            id: vm.id,
            client,
            url: format!("https://127.0.0.1:{origin}/"),
        })
    }
}
pub struct Machine {
    pub id: String,
    client: reqwest::Client,
    url: String,
}
impl Machine {
    pub async fn get(&self) -> anyhow::Result<reqwest::Response> {
        Ok(self.client.get(&self.url).send().await?)
    }
}
