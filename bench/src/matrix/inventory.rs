use super::case::{Case, MIB};

pub const SHARD_SCHEMA: &str = "full-v1-shards-v2";
pub const SHARDS: [&str; 13] = [
    "bulk-local-large",
    "bulk-local-medium",
    "bulk-local-tiny",
    "bulk-protocol-large",
    "bulk-protocol-medium",
    "bulk-protocol-tiny",
    "idle-a",
    "idle-b",
    "interactive",
    "special",
    "recovery",
    "objects",
    "guests",
];
pub const GUEST_CASES: [&str; 6] = [
    "guest-cold",
    "guest-interactive",
    "guest-sharing",
    "guest-restart",
    "guest-read-only",
    "guest-outbound-authority",
];
pub const FAULT_POINTS: [&str; 9] = [
    "plan-durable",
    "staged-object-durable",
    "mutation-before-ack",
    "accepted-progress-durable",
    "baseline-durable",
    "lost-ack",
    "scan-read-replace",
    "watch-overflow-observed",
    "batch-before-ack",
];

pub fn is_fault_point(variant: &str) -> bool {
    FAULT_POINTS.contains(&variant)
}

/// The full versioned matrix, in its fixed order; record names and order depend on it.
pub fn full_matrix() -> Vec<Case> {
    let mut cases = Vec::new();
    for mode in ["local", "protocol"] {
        for (count, size, label) in [
            (1, 256 * MIB, "large"),
            (4096, 64 * 1024, "medium"),
            (65536, 4096, "tiny"),
        ] {
            for direction in ["host-to-vm", "vm-to-host", "bidirectional"] {
                for high in [false, true] {
                    let rate = if high { "high" } else { "default" };
                    cases.push(Case {
                        mode,
                        direction,
                        count,
                        size,
                        high_rate: high,
                        ..Case::new(format!("bulk-{mode}-{label}-{direction}-{rate}"), "bulk")
                    });
                }
            }
        }
    }
    cases.push(Case {
        count: 4096,
        size: 64 * 1024,
        variant: "duplicate",
        ..Case::new("bulk-duplicate-content", "bulk")
    });
    for count in [10000, 80000, 99300] {
        for variant in ["nanoseconds", "whole-seconds"] {
            cases.push(Case {
                count,
                size: 128,
                variant,
                ..Case::new(format!("idle-{count}-{variant}"), "idle")
            });
        }
    }
    cases.push(Case {
        count: 80000,
        size: 1024,
        variant: "sdk",
        ..Case::new("generated-sdk", "idle")
    });
    for variant in ["symlinks", "sockets", "ignored-churn"] {
        cases.push(Case {
            count: 10000,
            size: 128,
            variant,
            ..Case::new(format!("idle-{variant}"), "idle")
        });
    }
    for direction in ["host-to-vm", "vm-to-host", "bidirectional"] {
        for variant in ["edit", "mode", "xattr", "rename", "subtree", "delete"] {
            cases.push(Case {
                direction,
                variant,
                count: 10000,
                size: 128,
                pairs: 1,
                ..Case::new(format!("interactive-{direction}-{variant}"), "interactive")
            });
        }
    }
    for policy in ["host-wins", "vm-wins"] {
        cases.push(Case {
            direction: "bidirectional",
            policy,
            count: 10000,
            size: 128,
            ..Case::new(format!("conflict-{policy}"), "conflict")
        });
    }
    for variant in [
        "sparse",
        "hardlinks",
        "names",
        "symlinks",
        "sockets",
        "oversized",
        "near-file-limit",
        "protection",
    ] {
        for direction in ["host-to-vm", "vm-to-host"] {
            cases.push(Case {
                direction,
                variant,
                ..Case::new(format!("special-{variant}-{direction}"), "special")
            });
        }
    }
    for (variant, attachments) in [("shared", 4), ("fairness", 2), ("independent", 1)] {
        cases.push(Case {
            mode: "worker",
            direction: "bidirectional",
            variant,
            count: 4096,
            size: 64 * 1024,
            attachments,
            ..Case::new(format!("workers-{variant}"), "sharing")
        });
    }
    for variant in [
        "yield",
        "cancel",
        "source-disconnect",
        "endpoint-restart",
        "plan-durable",
        "staged-object-durable",
        "mutation-before-ack",
        "accepted-progress-durable",
        "baseline-durable",
        "lost-ack",
        "scan-read-replace",
        "watch-overflow-observed",
        "enospc",
    ] {
        let mode = if variant == "source-disconnect" {
            "worker"
        } else {
            "protocol"
        };
        cases.push(Case {
            mode,
            variant,
            count: 256,
            size: 64 * 1024,
            pairs: 1,
            ..Case::new(format!("recovery-{variant}"), "recovery")
        });
    }
    for variant in [
        "cold",
        "warm",
        "metadata-latency",
        "multipart",
        "revoke",
        "failed-completion",
        "garage",
    ] {
        cases.push(Case {
            mode: "s3",
            variant,
            count: 64,
            size: 64 * 1024,
            ..Case::new(format!("objects-{variant}"), "objects")
        });
    }
    cases.push(Case {
        variant: "batch-before-ack",
        count: 64,
        size: 4096,
        pairs: 1,
        ..Case::new("recovery-batch-before-ack", "recovery")
    });
    cases
}
