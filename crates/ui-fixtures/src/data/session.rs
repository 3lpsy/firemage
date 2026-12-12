use uuid::Uuid;

use crate::schema::{BrowserSession, BrowserUser};

/// Deterministic reference clock: 2026-06-15T12:00:00Z.
pub const CLOCK_EPOCH_MS: i64 = 1_781_524_800_000;
pub const CLOCK_SECS: i64 = CLOCK_EPOCH_MS / 1000;

pub const DEMO_USER_ID: &str = "00000000-0000-4000-8000-000000000001";
pub const DEMO_MEMBER_ID: &str = "00000000-0000-4000-8000-000000000002";

pub const DEMO_VM_ID: &str = "00000000-0000-4000-8000-000000000010";
pub const DEMO_JOB_ID: &str = "00000000-0000-4000-8000-000000000011";
pub const DEMO_RUN_LATEST_ID: &str = "00000000-0000-4000-8000-000000000021";
pub const DEMO_RUN_OLDER_ID: &str = "00000000-0000-4000-8000-000000000020";

pub const DEMO_NETWORK_ID: &str = "00000000-0000-4000-8000-000000000030";
pub const DEMO_ASSET_ID: &str = "00000000-0000-4000-8000-000000000101";
pub const DEMO_ASSET_REMOTE_ID: &str = "00000000-0000-4000-8000-000000000102";
pub const DEMO_SNAP_ID: &str = "00000000-0000-4000-8000-000000000201";
pub const DEMO_POLICY_ID: &str = "00000000-0000-4000-8000-000000000301";
pub const DEMO_PROXY_ID: &str = "00000000-0000-4000-8000-000000000302";
pub const DEMO_POLICY_SECONDARY_ID: &str = "00000000-0000-4000-8000-000000000303";
pub const DEMO_PROXY_SECONDARY_ID: &str = "00000000-0000-4000-8000-000000000304";
pub const DEMO_MOUNT_ID: &str = "00000000-0000-4000-8000-000000000401";
pub const DEMO_SERVICE_ID: &str = "00000000-0000-4000-8000-000000000501";
pub const DEMO_ROUTE_ID: &str = "00000000-0000-4000-8000-000000000502";
pub const DEMO_PROVIDER_ID: &str = "00000000-0000-4000-8000-000000000601";
pub const DEMO_IDENTITY_ID: &str = "00000000-0000-4000-8000-000000000701";
pub const DEMO_TRUST_ID: &str = "00000000-0000-4000-8000-000000000702";
pub const DEMO_BINDING_ID: &str = "00000000-0000-4000-8000-000000000703";
pub const DEMO_IDENTITY_MANUAL_ID: &str = "00000000-0000-4000-8000-000000000704";
pub const DEMO_TRUST_UNUSED_ID: &str = "00000000-0000-4000-8000-000000000705";

pub const DEMO_VM_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000010);
pub const DEMO_HW_USB_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000801);
pub const DEMO_HW_IOS_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000802);
pub const DEMO_HW_BLE_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000803);
pub const DEMO_HW_OBS_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000804);
pub const DEMO_HW_GRANT_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000805);
pub const DEMO_HW_EVENT_UUID: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_000000000806);

pub fn signed_in_session() -> BrowserSession {
    BrowserSession {
        user: Some(BrowserUser {
            id: DEMO_USER_ID.to_owned(),
            username: "operator".to_owned(),
            admin: true,
        }),
        csrf_token: Some("fixture-csrf-token".to_owned()),
        password_enabled: true,
        oidc_enabled: true,
        session_expired: false,
        rum: None,
    }
}

pub fn member_session() -> BrowserSession {
    BrowserSession {
        user: Some(BrowserUser {
            id: DEMO_MEMBER_ID.to_owned(),
            username: "viewer".to_owned(),
            admin: false,
        }),
        csrf_token: Some("fixture-member-csrf".to_owned()),
        password_enabled: true,
        oidc_enabled: true,
        session_expired: false,
        rum: None,
    }
}

pub fn signed_out_session() -> BrowserSession {
    BrowserSession {
        user: None,
        csrf_token: None,
        password_enabled: true,
        oidc_enabled: true,
        session_expired: false,
        rum: None,
    }
}

pub fn expired_signed_out_session() -> BrowserSession {
    BrowserSession {
        session_expired: true,
        ..signed_out_session()
    }
}
