#[derive(Clone, Debug, PartialEq)]
pub struct RouteForm {
    pub id: String,
    pub name: String,
    pub hostnames: String,
    pub guest_port: String,
    pub guest_family: String,
    pub vm_id: String,
    pub transport: String,
    pub server_name: String,
    pub ca: String,
    pub pin: String,
    pub websocket: bool,
}
impl Default for RouteForm {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: String::new(),
            hostnames: String::new(),
            guest_port: "3000".into(),
            guest_family: "auto".into(),
            vm_id: String::new(),
            transport: "plain".into(),
            server_name: String::new(),
            ca: String::new(),
            pin: String::new(),
            websocket: false,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdentityForm {
    pub hostnames: String,
    pub certificate: String,
    pub private_key: String,
}
