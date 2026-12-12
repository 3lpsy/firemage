use super::*;
use anyhow::Context;
use futures_util::StreamExt;

async fn sample(
    server: &zbus::Connection,
    stream: &mut zbus::MessageStream,
    value: u8,
) -> anyhow::Result<zbus::Message> {
    server
        .emit_signal(
            None::<&str>,
            "/characteristic",
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                "org.bluez.GattCharacteristic1",
                properties(vec![("Value", Value::from(vec![value]))]),
                Vec::<String>::new(),
            ),
        )
        .await?;
    tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .with_context(|| format!("waiting for GATT sample {value}"))?
        .expect("signal stream")
        .map_err(Into::into)
}

fn samples(events: &mut tokio::sync::mpsc::Receiver<BluetoothEvent>) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let BluetoothEvent::Properties { values, .. } = event
            && let Some(BluetoothValue::Bytes(value)) = values.get("Value")
        {
            found.push(value.clone());
        }
    }
    found
}

async fn cached_sample(authority: &BluetoothAuthority) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(graph(authority).await?.into_iter().find_map(|object| {
        if let Some(BluetoothValue::Bytes(value)) = object.properties.get("Value") {
            Some(value.clone())
        } else {
            None
        }
    }))
}

#[tokio::test]
async fn cached_gatt_samples_follow_notification_lease_across_device_owners() -> anyhow::Result<()>
{
    let rig = Rig::new().await?;
    let a = rig.authority();
    let b = rig.authority();
    a.request(rig.connect()).await?;
    a.request(rig.notify(true)).await?;
    let watcher = BluetoothWatcher::fixture(rig.backend.clone());
    watcher.register(&a)?;
    watcher.register(&b)?;
    let mut b_events = b.events()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut stream =
        zbus::MessageStream::for_match_rule(rule, &rig.backend.connection, Some(16)).await?;
    let first = sample(&rig.server, &mut stream, 41).await?;
    watcher.notification(&rig.backend, &first).await?;
    assert_eq!(cached_sample(&a).await?, Some(vec![41]));
    assert_eq!(cached_sample(&b).await?, None);
    let queued = sample(&rig.server, &mut stream, 42).await?;

    a.request(BluetoothRequest::Disconnect {
        device: rig.id("/one"),
    })
    .await?;
    a.shutdown().await;
    b.request(rig.connect()).await?;
    b.request(rig.notify(true)).await?;
    assert_eq!(cached_sample(&b).await?, None);
    watcher.notification(&rig.backend, &queued).await?;
    assert_eq!(cached_sample(&b).await?, None);
    assert!(samples(&mut b_events).is_empty());

    let current = sample(&rig.server, &mut stream, 43).await?;
    watcher.notification(&rig.backend, &current).await?;
    assert_eq!(samples(&mut b_events), vec![vec![43]]);
    assert_eq!(cached_sample(&b).await?, Some(vec![43]));
    // A new client or repeated StartNotify uses the same live lease and retains its sample.
    b.request(rig.notify(true)).await?;
    assert_eq!(cached_sample(&b).await?, Some(vec![43]));
    rig.inventory
        .write()
        .unwrap()
        .objects
        .get_mut("/characteristic")
        .unwrap()
        .properties
        .insert("Value".into(), BluetoothValue::Bytes(vec![99]));
    assert_eq!(cached_sample(&b).await?, Some(vec![43]));

    b.request(rig.notify(false)).await?;
    b.request(rig.notify(true)).await?;
    assert_eq!(cached_sample(&b).await?, None);
    Ok(())
}

#[tokio::test]
async fn gatt_signals_preserve_repeated_and_queued_samples_without_snapshot_duplicates()
-> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    let b = rig.authority();
    a.request(rig.connect()).await?;
    rig.connection(true);
    a.request(rig.notify(true)).await?;
    let watcher = BluetoothWatcher::fixture(rig.backend.clone());
    watcher.register(&a)?;
    watcher.register(&b)?;
    let mut a_events = a.events()?;
    let mut b_events = b.events()?;
    a.changed()?;
    b.changed()?;
    let _ = samples(&mut a_events);
    let _ = samples(&mut b_events);
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut stream =
        zbus::MessageStream::for_match_rule(rule, &rig.backend.connection, Some(16)).await?;
    // Inventory is already ahead of both queued payloads; a snapshot cannot recover the first.
    let one = sample(&rig.server, &mut stream, 1).await?;
    let repeated = sample(&rig.server, &mut stream, 1).await?;
    let two = sample(&rig.server, &mut stream, 2).await?;
    rig.inventory
        .write()
        .unwrap()
        .objects
        .get_mut("/characteristic")
        .unwrap()
        .properties
        .insert("Value".into(), BluetoothValue::Bytes(vec![2]));
    for message in [&one, &repeated, &two] {
        assert!(watcher.notification(&rig.backend, message).await?);
    }
    a.changed()?;
    b.changed()?;
    assert_eq!(samples(&mut a_events), vec![vec![1], vec![1], vec![2]]);
    assert!(samples(&mut b_events).is_empty());

    // StartNotify owns the operation lock until its successful reply's lease is published.
    let during_start = sample(&rig.server, &mut stream, 8).await?;
    let operation = rig.backend.operations.lock().await;
    let target_id = rig.inventory.read().unwrap().objects["/characteristic"].id;
    let lease = rig
        .backend
        .leases
        .lock()
        .unwrap()
        .notifications
        .remove(&target_id)
        .unwrap();
    let delivery = watcher.notification(&rig.backend, &during_start);
    tokio::pin!(delivery);
    assert!(matches!(
        futures_util::poll!(delivery.as_mut()),
        std::task::Poll::Pending
    ));
    rig.backend
        .leases
        .lock()
        .unwrap()
        .notifications
        .insert(target_id, lease);
    drop(operation);
    delivery.await?;
    assert_eq!(samples(&mut a_events), vec![vec![8]]);

    let forged = zbus::Message::signal(
        "/characteristic",
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
    )?
    .sender(":1.9999")?
    .build(&(
        "org.bluez.GattCharacteristic1",
        properties(vec![("Value", Value::from(vec![3u8]))]),
        Vec::<String>::new(),
    ))?;
    assert!(!watcher.notification(&rig.backend, &forged).await?);
    assert!(samples(&mut a_events).is_empty());

    // A signal queued under the previous subscription cannot cross stop/start, even for one owner.
    let stale = sample(&rig.server, &mut stream, 4).await?;
    a.request(rig.notify(false)).await?;
    let mut invalidated_value = false;
    while let Ok(event) = a_events.try_recv() {
        if let BluetoothEvent::Properties { invalidated, .. } = event {
            invalidated_value |= invalidated.iter().any(|name| name == "Value");
        }
    }
    assert!(
        invalidated_value,
        "unsubscribe must invalidate the guest's cached Value"
    );
    a.request(rig.notify(true)).await?;
    watcher.notification(&rig.backend, &stale).await?;
    assert!(samples(&mut a_events).is_empty());
    let current = sample(&rig.server, &mut stream, 5).await?;
    watcher.notification(&rig.backend, &current).await?;
    assert_eq!(samples(&mut a_events), vec![vec![5]]);

    let disconnected = sample(&rig.server, &mut stream, 6).await?;
    rig.connection(false);
    watcher.notification(&rig.backend, &disconnected).await?;
    assert!(samples(&mut a_events).is_empty());
    a.request(rig.connect()).await?;
    rig.connection(true);
    a.request(rig.notify(true)).await?;
    let revoked = sample(&rig.server, &mut stream, 7).await?;
    a.revoke();
    watcher.notification(&rig.backend, &revoked).await?;
    assert!(samples(&mut a_events).is_empty());
    Ok(())
}

#[tokio::test]
async fn queued_gatt_signal_dies_with_object_or_bluez_owner() -> anyhow::Result<()> {
    let rig = Rig::new().await?;
    let a = rig.authority();
    a.request(rig.connect()).await?;
    rig.connection(true);
    a.request(rig.notify(true)).await?;
    let watcher = BluetoothWatcher::fixture(rig.backend.clone());
    watcher.register(&a)?;
    let mut events = a.events()?;
    a.changed()?;
    let _ = samples(&mut events);
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut stream =
        zbus::MessageStream::for_match_rule(rule, &rig.backend.connection, Some(16)).await?;
    let old = sample(&rig.server, &mut stream, 1).await?;
    rig.inventory
        .write()
        .unwrap()
        .objects
        .get_mut("/characteristic")
        .unwrap()
        .id = Uuid::new_v4();
    watcher.notification(&rig.backend, &old).await?;
    assert!(samples(&mut events).is_empty());
    rig.backend.retire();
    a.request(rig.notify(true)).await?;
    let queued = sample(&rig.server, &mut stream, 2).await?;
    rig.server.release_name("org.bluez").await?;
    let replacement = Builder::unix_stream(tokio::net::UnixStream::connect(&rig.bus.path).await?)
        .name("org.bluez")?
        .build()
        .await?;
    assert!(watcher.notification(&rig.backend, &queued).await.is_err());
    assert!(samples(&mut events).is_empty());
    assert!(rig.backend.cancel.is_cancelled());
    replacement.close().await?;
    Ok(())
}
