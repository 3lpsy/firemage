use super::{
    adapter::Adapter,
    device::Device,
    gatt::{Characteristic, Descriptor, Service},
    state::*,
};
use zbus::{Connection, ObjectServer, connection::Builder};

pub(super) async fn connect(address: &str, state: State) -> anyhow::Result<Connection> {
    let connection = Builder::address(address)?
        .name("org.bluez")?
        .serve_at("/", zbus::fdo::ObjectManager)?
        .build()
        .await?;
    for index in 0..2 {
        connection
            .object_server()
            .at(
                adapter_path(index),
                Adapter {
                    state: state.clone(),
                    index,
                },
            )
            .await?;
    }
    Ok(connection)
}

pub(super) async fn add_device(
    server: &ObjectServer,
    state: State,
    index: usize,
) -> anyhow::Result<()> {
    if state.0.lock().unwrap().visible[index] {
        return Ok(());
    }
    server
        .at(
            device_path(index),
            Device {
                state: state.clone(),
                index,
            },
        )
        .await?;
    server.at(service_path(index), Service { index }).await?;
    server
        .at(
            characteristic_path(index),
            Characteristic {
                state: state.clone(),
                index,
            },
        )
        .await?;
    server
        .at(
            descriptor_path(index),
            Descriptor {
                state: state.clone(),
                index,
            },
        )
        .await?;
    state.0.lock().unwrap().visible[index] = true;
    Ok(())
}

pub(super) async fn remove_device(
    connection: &Connection,
    state: &State,
    index: usize,
) -> anyhow::Result<()> {
    if !state.0.lock().unwrap().visible[index] {
        return Ok(());
    }
    let server = connection.object_server();
    server
        .remove::<Descriptor, _>(descriptor_path(index))
        .await?;
    server
        .remove::<Characteristic, _>(characteristic_path(index))
        .await?;
    server.remove::<Service, _>(service_path(index)).await?;
    server.remove::<Device, _>(device_path(index)).await?;
    let mut data = state.0.lock().unwrap();
    data.visible[index] = false;
    data.connected[index] = false;
    data.notifying[index] = false;
    Ok(())
}
