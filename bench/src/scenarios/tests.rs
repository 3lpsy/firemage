use super::*;
use crate::matrix::Case;
use crate::oracle::{Options, snapshot};
use std::path::PathBuf;

/// A real probe (`FIREMAGE_BENCH_PROBE`) syncing a small local case to strict convergence.
#[test]
#[ignore = "requires a built firemage-mount-bench in FIREMAGE_BENCH_PROBE"]
fn small_local_case_converges_through_the_real_probe() {
    let probe = PathBuf::from(std::env::var("FIREMAGE_BENCH_PROBE").expect("probe path"));
    let root = tempfile::tempdir().unwrap();
    for (direction, variant, family) in [
        ("host-to-vm", "", "bulk"),
        ("bidirectional", "", "conflict"),
        ("vm-to-host", "edit", "interactive"),
    ] {
        let case = Case {
            mode: "local",
            direction,
            variant,
            count: 64,
            size: 4096,
            pairs: 1,
            ..Case::new(format!("smoke-{family}"), family)
        };
        let case_root =
            crate::control::owned_root(root.path(), &format!("smoke-{family}")).unwrap();
        let result = run_case(
            &probe,
            &case,
            &case_root,
            &case_root.join("probe.log"),
            Run::default(),
        )
        .unwrap_or_else(|error| panic!("{family}: {}", error.label()));
        assert_eq!(result["timing_schema"], "convergence-v1");
        assert!(
            result["post_reopen_validation"]["reopen_wall_ns"].is_u64(),
            "{family}: {result}"
        );
        let source = snapshot(&case_root.join("source"), &Options::default()).unwrap();
        assert_eq!(
            source,
            snapshot(&case_root.join("guest-0"), &Options::default()).unwrap()
        );
        let record = serde_json::json!({"case": case.name, "family": family, "revision": "candidate", "status": "passed",
            "result": crate::report::compact(result)});
        assert!(!crate::report::summarize(&[record]).unwrap()[&case.name]["candidate"].is_null());
    }
}
