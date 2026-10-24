use super::matches::canonical_match;
#[test]
fn matches_cannot_subscribe_to_other_connections_or_methods() {
    for rule in [
        "type='method_call'",
        "type='signal',eavesdrop='true'",
        "type='signal',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0=':1.99'",
        "type='signal',interface='org.freedesktop.DBus.Properties',sender=':1.99'",
    ] {
        assert!(canonical_match(rule, ":1.0", ":1.1").is_err());
    }
    assert_eq!(
        canonical_match(
            "type='signal',interface='org.freedesktop.DBus.Properties'",
            ":1.0",
            ":1.1"
        )
        .unwrap(),
        "interface='org.freedesktop.DBus.Properties',sender=':1.0',type='signal'"
    );
}

#[tokio::test]
async fn powered_noop_has_bounded_typed_arguments() -> anyhow::Result<()> {
    let message = zbus::Message::method_call("/org/bluez/hci1", "Set")?
        .destination("org.bluez")?
        .interface("org.freedesktop.DBus.Properties")?
        .build(&(
            "org.bluez.Adapter1",
            "Powered",
            zbus::zvariant::Value::from(true),
        ))?;
    let frame = crate::BusFrame::read(&mut message.data().bytes()).await?;
    assert_eq!(frame.header()?.signature().to_string(), "(ssv)");
    let ((name, key, value), length): ((String, String, zbus::zvariant::OwnedValue), _) =
        frame.body().deserialize()?;
    assert_eq!(length, frame.body().len());
    assert_eq!(name, "org.bluez.Adapter1");
    assert_eq!(key, "Powered");
    assert!(bool::try_from(value)?);
    Ok(())
}
