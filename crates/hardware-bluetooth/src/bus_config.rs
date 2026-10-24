/// Generate a private compatibility bus, with no host configuration or service activation.
pub fn private_bus_config(frontend_uid: u32) -> anyhow::Result<String> {
    anyhow::ensure!(
        frontend_uid > 0 && frontend_uid < u32::MAX,
        "private Bluetooth bus requires a non-root frontend"
    );
    Ok(format!(
        r#"<busconfig>
  <type>session</type>
  <listen>unix:path=/bus/socket</listen>
  <auth>EXTERNAL</auth>
  <auth>ANONYMOUS</auth>
  <allow_anonymous/>
  <keep_umask/>
  <limit name="max_incoming_bytes">2097152</limit>
  <limit name="max_outgoing_bytes">2097152</limit>
  <limit name="max_message_size">1048576</limit>
  <limit name="max_message_unix_fds">0</limit>
  <limit name="max_incoming_unix_fds">16</limit>
  <limit name="max_outgoing_unix_fds">16</limit>
  <limit name="max_match_rules_per_connection">64</limit>
  <limit name="max_replies_per_connection">64</limit>
  <limit name="max_completed_connections">66</limit>
  <limit name="max_incomplete_connections">16</limit>
  <limit name="auth_timeout">5000</limit>
  <policy context="default">
    <allow user="*"/>
    <deny own="*"/>
    <deny send_destination="*"/>
    <deny receive_sender="*"/>
    <allow send_destination="org.bluez" send_type="method_call"/>
    <allow send_destination="org.freedesktop.DBus" send_type="method_call"/>
    <allow receive_sender="org.bluez"/>
    <allow receive_sender="org.freedesktop.DBus"/>
    <allow receive_type="method_return" receive_requested_reply="true"/>
    <allow receive_type="error" receive_requested_reply="true"/>
    <allow receive_type="signal" receive_interface="org.freedesktop.DBus" receive_member="NameAcquired"/>
    <allow receive_type="signal" receive_interface="org.freedesktop.DBus" receive_member="NameLost"/>
    <allow receive_type="signal" receive_interface="org.freedesktop.DBus" receive_member="NameOwnerChanged"/>
    <deny send_type="signal"/>

  </policy>
  <policy user="{frontend_uid}">
    <allow own="org.bluez"/>
    <allow receive_type="method_call"/>
    <allow send_type="method_return"/>
    <allow send_type="error"/>
    <allow send_type="signal"/>
  </policy>
</busconfig>"#
    ))
}
