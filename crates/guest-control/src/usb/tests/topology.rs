#![allow(unsafe_code)]
use super::super::{driver::Driver, registry::Registry, state::State, sysfs::Directory};
use firemage_guest_control_protocol::{USB_VERSION, UsbDataHello, UsbPrepare, UsbSpeed, UsbToken};
use std::{
    fs::{self, File},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    sync::{Mutex, atomic::AtomicBool},
};
use uuid::Uuid;

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        let fixture = Self(tempfile::tempdir().unwrap());
        for (controller, buses) in [
            (0, [(71, "480"), (9, "10000")]),
            (1, [(112, "480"), (7, "20000")]),
        ] {
            let path = fixture.0.path().join(format!("vhci_hcd.{controller}"));
            fs::create_dir(&path).unwrap();
            for (bus, speed) in buses {
                let hub = path.join(format!("usb{bus}"));
                fs::create_dir(&hub).unwrap();
                for (name, value) in [
                    ("busnum", bus.to_string()),
                    ("speed", speed.to_string()),
                    ("maxchild", "2".into()),
                ] {
                    fs::write(hub.join(name), value).unwrap();
                }
            }
            let mut status = "hub port sta spd dev sockfd local_busid\n".to_owned();
            for local in 0..4 {
                status += &format!(
                    "{} {} 4 0 00000000 0 0-0\n",
                    if local < 2 { "hs" } else { "ss" },
                    controller * 4 + local
                );
            }
            let name = if controller == 0 {
                "status".into()
            } else {
                format!("status.{controller}")
            };
            fs::write(fixture.0.path().join("vhci_hcd.0").join(name), status).unwrap();
        }
        fs::write(fixture.0.path().join("vhci_hcd.0/nports"), "8").unwrap();
        fs::write(fixture.0.path().join("vhci_hcd.0/attach"), "").unwrap();
        fs::write(fixture.0.path().join("vhci_hcd.0/usbip_debug"), "0\n").unwrap();
        fixture
    }

    fn driver(&self) -> Driver {
        // Production always selects UID 0; the fixture checks the same rules against its actual owner.
        let platform = Directory::open(self.0.path(), unsafe { libc::geteuid() }).unwrap();
        Driver {
            directory: platform.child("vhci_hcd.0").unwrap(),
            platform,
        }
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn registry(&self) -> Registry {
        Registry {
            inner: Mutex::new(State {
                driver: Some(self.driver()),
                ..State::default()
            }),
            listening: AtomicBool::new(true),
        }
    }
}

fn request() -> UsbPrepare {
    UsbPrepare {
        attachment: Uuid::new_v4(),
        generation: 1,
        devid: 0x10002,
        speed: UsbSpeed::High,
        token: UsbToken::try_from("ab".repeat(32)).unwrap(),
    }
}

#[test]
fn free_ports_wait_for_old_children_across_actual_hubs_and_controllers() {
    let fixture = Fixture::new();
    let stale = [
        "vhci_hcd.0/usb71/71-1",
        "vhci_hcd.0/usb9/9-2",
        "vhci_hcd.1/usb112/112-2",
        "vhci_hcd.1/usb7/7-1",
    ];
    for path in stale {
        fs::create_dir(fixture.root().join(path)).unwrap();
    }
    let driver = fixture.driver();
    let ports = driver.ports().unwrap();
    for number in 0..8 {
        assert_eq!(
            ports[&number].is_available(),
            ![0, 3, 5, 6].contains(&number)
        );
    }
    fs::write(fixture.root().join("vhci_hcd.0/usb9/speed"), "5000").unwrap();
    assert!(!driver.ports().unwrap()[&3].is_available());
    let registry = fixture.registry();
    let first = request();
    registry.prepare(first.clone()).unwrap();
    assert_eq!(registry.lock().unwrap().entries[&first.attachment].port, 1);
    for path in stale {
        fs::remove_dir(fixture.root().join(path)).unwrap();
    }
    assert!(
        driver
            .ports()
            .unwrap()
            .values()
            .all(|port| port.is_available())
    );
    let next = request();
    registry.prepare(next.clone()).unwrap();
    assert_eq!(registry.lock().unwrap().entries[&next.attachment].port, 0);
}

#[test]
fn handoff_rechecks_child_removal_before_writing_the_kernel_attach_attribute() {
    let fixture = Fixture::new();
    let registry = fixture.registry();
    let request = request();
    registry.prepare(request.clone()).unwrap();
    let hello = UsbDataHello {
        version: USB_VERSION,
        attachment: request.attachment,
        generation: request.generation,
        token: request.token,
    };
    registry.consume(&hello).unwrap();
    fs::create_dir(fixture.root().join("vhci_hcd.0/usb71/71-1")).unwrap();
    assert!(
        registry
            .attach(&hello, &File::open("/dev/null").unwrap())
            .is_err()
    );
    assert_eq!(
        fs::read(fixture.root().join("vhci_hcd.0/attach")).unwrap(),
        b""
    );
}

#[test]
fn malformed_hub_mapping_is_rejected_instead_of_guessing_a_port() {
    for (path, value) in [
        ("vhci_hcd.0/usb9/speed", "480"),
        ("vhci_hcd.1/usb7/busnum", "8"),
        ("vhci_hcd.1/usb112/maxchild", "3"),
        ("vhci_hcd.0/nports", "7"),
    ] {
        let fixture = Fixture::new();
        fs::write(fixture.root().join(path), value).unwrap();
        assert!(fixture.driver().ports().is_err(), "{path}");
    }
    let fixture = Fixture::new();
    let path = fixture.root().join("vhci_hcd.0/status.1");
    fs::write(
        &path,
        fs::read_to_string(&path).unwrap().replace("hs 4", "ss 4"),
    )
    .unwrap();
    assert!(fixture.driver().ports().is_err());
    let fixture = Fixture::new();
    fs::remove_dir_all(fixture.root().join("vhci_hcd.1/usb7")).unwrap();
    assert!(fixture.driver().ports().is_err());
}

#[test]
fn sysfs_links_permissions_and_owner_mismatches_cannot_make_a_port_available() {
    let fixture = Fixture::new();
    symlink("missing", fixture.root().join("vhci_hcd.0/usb71/71-1")).unwrap();
    assert!(!fixture.driver().ports().unwrap()[&0].is_available());
    let speed = fixture.root().join("vhci_hcd.0/usb9/speed");
    fs::set_permissions(&speed, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(fixture.driver().ports().is_err());
    fs::remove_file(&speed).unwrap();
    symlink("../usb71/speed", &speed).unwrap();
    assert!(fixture.driver().ports().is_err());
    assert!(Directory::open(fixture.root(), unsafe { libc::geteuid() } ^ 1).is_err());
    assert!(
        Directory::open(fixture.root(), unsafe { libc::geteuid() })
            .unwrap()
            .child("../")
            .is_err()
    );
}
