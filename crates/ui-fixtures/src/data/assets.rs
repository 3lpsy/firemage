use firemage_wire::{
    AssetSourceAuth, AssetSourceKind, DestinationDns, EditableText, FileAsset, FileAssetLimits,
    FileAssetText, Kernel, LineEndings, OutboundConnection, ResourceSourceView,
};

use super::session::{CLOCK_SECS, DEMO_ASSET_ID, DEMO_ASSET_REMOTE_ID};

pub fn demo_kernels() -> Vec<Kernel> {
    vec![
        Kernel {
            name: "vmlinux-6.12".to_owned(),
            alias: Some("stable-6.12".to_owned()),
            size_bytes: 34_603_008,
            vm_count: 2,
        },
        Kernel {
            name: "vmlinux-6.11-archive".to_owned(),
            alias: Some("archive-6.11".to_owned()),
            size_bytes: 33_554_432,
            vm_count: 0,
        },
    ]
}

pub fn demo_assets() -> Vec<FileAsset> {
    vec![
        FileAsset {
            source_kind: AssetSourceKind::Uploaded,
            resolved_commit: None,
            id: DEMO_ASSET_ID.to_owned(),
            alias: "bootstrap-script".to_owned(),
            filename: "bootstrap.sh".to_owned(),
            size_bytes: 256,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            created_at: CLOCK_SECS - 86_400,
            updated_at: CLOCK_SECS - 3_600,
            vm_count: 1,
        },
        FileAsset {
            source_kind: AssetSourceKind::Url,
            resolved_commit: None,
            id: DEMO_ASSET_REMOTE_ID.to_owned(),
            alias: "ci-helper-archive".to_owned(),
            filename: "ci-helper.tar.gz".to_owned(),
            size_bytes: 4_096,
            sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
            created_at: CLOCK_SECS - 43_200,
            updated_at: CLOCK_SECS - 1_800,
            vm_count: 0,
        },
    ]
}

pub fn demo_asset_text() -> FileAssetText {
    FileAssetText {
        asset: FileAsset {
            source_kind: AssetSourceKind::Uploaded,
            resolved_commit: None,
            id: DEMO_ASSET_ID.to_owned(),
            alias: "bootstrap-script".to_owned(),
            filename: "bootstrap.sh".to_owned(),
            size_bytes: 128,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            created_at: CLOCK_SECS - 86_400,
            updated_at: CLOCK_SECS - 3_600,
            vm_count: 1,
        },
        text: Some(EditableText {
            content: "#!/bin/sh\nset -eu\necho \"Sandbox bootstrap ready\"\n".to_owned(),
            line_endings: LineEndings::Lf,
        }),
        reason: None,
    }
}

pub fn demo_asset_limits() -> FileAssetLimits {
    FileAssetLimits {
        max_bytes: 64 * 1024 * 1024,
    }
}

pub fn demo_asset_source() -> ResourceSourceView {
    ResourceSourceView {
        source_kind: AssetSourceKind::Url,
        auth: AssetSourceAuth::default(),
        git: None,
        resolved_commit: None,
        observed_host_key: None,
        revision: 1,
        url: "https://artifacts.example.test/firemage/ci-helper.tar.gz".to_owned(),
        sha256: Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned()),
        connection: OutboundConnection::direct(),
        effective_dns: DestinationDns::Server,
    }
}
