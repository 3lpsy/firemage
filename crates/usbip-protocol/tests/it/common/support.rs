#![allow(dead_code)]

use firemage_usbip_protocol::{Action, DescriptorLayout, DeviceSession, HEADER_BYTES};

pub const DEVICE: u32 = 0x0001_0002;

pub fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

pub fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub fn interface(number: u8, alternate: u8, class: u8, endpoints: &[(u8, u8)]) -> Vec<u8> {
    let mut result = vec![
        9,
        4,
        number,
        alternate,
        endpoints.len() as u8,
        class,
        0,
        0,
        0,
    ];
    for &(address, kind) in endpoints {
        result.extend([7, 5, address, kind, 64, 0, 1]);
    }
    result
}

pub fn configuration(number: u8, count: u8, interfaces: &[Vec<u8>]) -> Vec<u8> {
    let length = 9 + interfaces.iter().map(Vec::len).sum::<usize>();
    let mut result = vec![
        9,
        2,
        length as u8,
        (length >> 8) as u8,
        count,
        number,
        0,
        0x80,
        50,
    ];
    for interface in interfaces {
        result.extend(interface);
    }
    result
}

pub fn device(configurations: &[Vec<u8>]) -> Vec<u8> {
    let mut result = vec![
        18,
        1,
        0,
        2,
        0,
        0,
        0,
        64,
        0x34,
        0x12,
        0x78,
        0x56,
        0,
        1,
        0,
        0,
        0,
        configurations.len() as u8,
    ];
    for configuration in configurations {
        result.extend(configuration);
    }
    result
}

pub fn descriptors() -> Vec<u8> {
    device(&[
        configuration(
            1,
            3,
            &[
                interface(0, 0, 0xff, &[(1, 2), (0x81, 2)]),
                interface(0, 1, 0xff, &[(1, 1), (0x81, 1)]),
                interface(1, 0, 3, &[(0x82, 3)]),
                interface(1, 1, 3, &[(0x83, 3)]),
                interface(2, 0, 0xff, &[(0x84, 0)]),
            ],
        ),
        configuration(2, 1, &[interface(0, 0, 0xff, &[(0x81, 1), (1, 1)])]),
    ])
}

pub fn session() -> DeviceSession {
    session_with(1, &[])
}

pub fn session_with(configuration: u8, alternates: &[(u8, u8)]) -> DeviceSession {
    from_layout(
        DescriptorLayout::parse(&descriptors()).unwrap(),
        configuration,
        alternates,
    )
}

pub fn from_layout(
    layout: DescriptorLayout,
    configuration: u8,
    alternates: &[(u8, u8)],
) -> DeviceSession {
    let observed = layout.expected_layout(configuration, alternates).unwrap();
    DeviceSession::new(DEVICE, layout, &observed).unwrap()
}

pub fn finish_change(state: &mut DeviceSession, sequence: u32) {
    let Action::ConfirmLayout {
        sequence: request,
        expected,
    } = state.accept_host(&completion(sequence, 0, 0, 0)).unwrap()
    else {
        panic!("missing host layout confirmation");
    };
    assert_eq!(request, sequence);
    assert_eq!(
        state.confirm_layout(sequence, &expected).unwrap(),
        Action::Forward
    );
}

pub fn submit(
    sequence: u32,
    direction: u32,
    endpoint: u32,
    length: usize,
    packets: usize,
) -> Vec<u8> {
    let mut result = vec![0; HEADER_BYTES + if direction == 0 { length } else { 0 }];
    for (offset, value) in [
        (0, 1),
        (4, sequence),
        (8, DEVICE),
        (12, direction),
        (16, endpoint),
        (24, length as u32),
        (32, packets as u32),
    ] {
        put(&mut result, offset, value);
    }
    result
}

pub fn control(sequence: u32, setup: [u8; 8]) -> Vec<u8> {
    let length = u16::from_le_bytes([setup[6], setup[7]]) as usize;
    let direction = u32::from(setup[0] & 0x80 != 0 && length != 0);
    let mut result = submit(sequence, direction, 0, length, 0);
    result[40..48].copy_from_slice(&setup);
    result
}

pub fn unlink(sequence: u32, target: u32) -> Vec<u8> {
    let mut result = submit(sequence, 0, 0, 0, 0);
    put(&mut result, 0, 2);
    put(&mut result, 20, target);
    result
}

pub fn completion(sequence: u32, direction: u32, actual: usize, packets: usize) -> Vec<u8> {
    let mut result = vec![0; HEADER_BYTES + if direction == 1 { actual } else { 0 }];
    put(&mut result, 0, 3);
    put(&mut result, 4, sequence);
    put(&mut result, 24, actual as u32);
    put(&mut result, 32, packets as u32);
    for (index, byte) in result[HEADER_BYTES..].iter_mut().enumerate() {
        *byte = index as u8;
    }
    result
}

pub fn unlinked(sequence: u32, status: i32) -> Vec<u8> {
    let mut result = completion(sequence, 0, 0, 0);
    put(&mut result, 0, 4);
    put(&mut result, 20, status as u32);
    result
}

pub fn packet(offset: u32, length: u32, actual: u32, status: i32) -> Vec<u8> {
    [offset, length, actual, status as u32]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect()
}
