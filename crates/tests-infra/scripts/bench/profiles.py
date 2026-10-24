"""The full versioned matrix is explicit, including cases requiring fault hooks."""
from dataclasses import asdict, dataclass, replace

MIB = 1024 * 1024
LIMITS = {"max_entries": 100000, "max_file_bytes": 4 * 1024 ** 3,
          "max_total_bytes": 32 * 1024 ** 3, "max_baseline_revisions": 256,
          "max_frame_bytes": MIB, "max_streams": 8, "max_bytes_per_second": 16 * MIB}


@dataclass(frozen=True)
class Case:
    name: str
    family: str
    mode: str = "protocol"
    direction: str = "host-to-vm"
    variant: str = ""
    count: int = 64
    size: int = 4096
    attachments: int = 1
    policy: str = "host-wins"
    pairs: int = 3
    high_rate: bool = False
    timeout: int = 600

    def config(self, root):
        limits = dict(LIMITS)
        if self.high_rate:
            limits["max_bytes_per_second"] = 1024 * MIB
        if self.family == "special":
            limits["max_file_bytes"] = 16 * MIB
        return {"schema": 1, "root": str(root), "mode": self.mode,
                "direction": self.direction, "conflict_policy": self.policy,
                "limits": limits, "attachments": self.attachments, "include": ["**"],
                "ignore": ["ignored"] if self.variant == "ignored-churn" else [],
                "permissions": {"xattrs": ["user.firemage-bench"]}}

    def metadata(self):
        return asdict(self)


def full_matrix():
    cases = []
    for mode in ("local", "protocol"):
        for count, size, label in ((1, 256 * MIB, "large"), (4096, 64 * 1024, "medium"), (65536, 4096, "tiny")):
            for direction in ("host-to-vm", "vm-to-host", "bidirectional"):
                for high in (False, True):
                    cases.append(Case(f"bulk-{mode}-{label}-{direction}-{'high' if high else 'default'}",
                                      "bulk", mode, direction, count=count, size=size, high_rate=high))
    cases.append(Case("bulk-duplicate-content", "bulk", count=4096, size=64 * 1024, variant="duplicate"))
    for count in (10000, 80000, 99300):
        for variant in ("nanoseconds", "whole-seconds"):
            cases.append(Case(f"idle-{count}-{variant}", "idle", count=count, size=128, variant=variant))
    cases.append(Case("generated-sdk", "idle", count=80000, size=1024, variant="sdk"))
    for variant in ("symlinks", "sockets", "ignored-churn"):
        cases.append(Case(f"idle-{variant}", "idle", count=10000, size=128, variant=variant))
    for direction in ("host-to-vm", "vm-to-host", "bidirectional"):
        for variant in ("edit", "mode", "xattr", "rename", "subtree", "delete"):
            cases.append(Case(f"interactive-{direction}-{variant}", "interactive", direction=direction,
                              variant=variant, count=10000, size=128, pairs=1))
    for policy in ("host-wins", "vm-wins"):
        cases.append(Case(f"conflict-{policy}", "conflict", direction="bidirectional",
                          policy=policy, count=10000, size=128))
    for variant in ("sparse", "hardlinks", "names", "symlinks", "sockets", "oversized", "near-file-limit", "protection"):
        for direction in ("host-to-vm", "vm-to-host"):
            cases.append(Case(f"special-{variant}-{direction}", "special", direction=direction, variant=variant))
    for variant, attachments in (("shared", 4), ("fairness", 2), ("independent", 1)):
        cases.append(Case(f"workers-{variant}", "sharing", "worker", "bidirectional", variant,
                          count=4096, size=64 * 1024, attachments=attachments))
    for variant in ("yield", "cancel", "source-disconnect", "endpoint-restart", "plan-durable",
                    "staged-object-durable", "mutation-before-ack", "accepted-progress-durable",
                    "baseline-durable", "lost-ack", "scan-read-replace", "watch-overflow-observed", "enospc"):
        cases.append(Case(f"recovery-{variant}", "recovery", "worker" if variant == "source-disconnect" else "protocol",
                          variant=variant, count=256, size=64 * 1024, pairs=1))
    for variant in ("cold", "warm", "metadata-latency", "multipart", "revoke", "failed-completion", "garage"):
        cases.append(Case(f"objects-{variant}", "objects", "s3", variant=variant, count=64, size=64 * 1024))
    cases.append(Case("recovery-batch-before-ack", "recovery", variant="batch-before-ack",
                      count=64, size=4096, pairs=1))
    return cases


GUEST_CASES = ("guest-cold", "guest-interactive", "guest-sharing", "guest-restart",
               "guest-read-only", "guest-outbound-authority")

SHARD_SCHEMA = "full-v1-shards-v2"
SHARDS = ("bulk-local-large", "bulk-local-medium", "bulk-local-tiny",
          "bulk-protocol-large", "bulk-protocol-medium", "bulk-protocol-tiny",
          "idle-a", "idle-b", "interactive", "special", "recovery", "objects", "guests")
FAULT_POINTS = {"plan-durable", "staged-object-durable", "mutation-before-ack",
                "accepted-progress-durable", "baseline-durable", "lost-ack",
                "scan-read-replace", "watch-overflow-observed", "batch-before-ack"}


def execution_scope(shard, case_name="", mode="acceptance", revision="candidate"):
    selected_cases(shard, case_name)
    if mode not in ("acceptance", "first-sync", "worker-memory") or revision not in ("candidate", "baseline", "instrumented-candidate"):
        raise ValueError("Unknown benchmark execution mode or revision")
    if mode == "worker-memory":
        if (shard, case_name, revision) != ("idle-b", "generated-sdk", "candidate"):
            raise ValueError("Worker memory requires idle-b/generated-sdk/candidate")
        return mode, revision
    if mode == "acceptance":
        if revision != "candidate":
            raise ValueError("Revision selection is only available for first-sync diagnostics")
    else:
        case = next((case for case in full_matrix() if case.name == case_name), None)
        if (case is None or case.family not in ("bulk", "idle") or
                case.variant not in ("", "sdk", "duplicate", "nanoseconds", "whole-seconds")):
            raise ValueError("First-sync requires one exact regular bulk or idle case")
        if revision == "instrumented-candidate" and (case.mode not in ("local", "protocol") or case.attachments != 1):
            raise ValueError("Batch attribution requires one local or protocol attachment")
    return mode, revision


def execution_records(shard, case_name="", mode="acceptance", revision="candidate"):
    execution_scope(shard, case_name, mode, revision)
    return [(case_name, 0, revision)] if mode != "acceptance" else expected_records(shard, case_name)


def execution_case(case, mode):
    if mode == "worker-memory":
        if case.name != "generated-sdk":
            raise ValueError("Worker memory requires the generated SDK")
        return replace(case, mode="worker", direction="vm-to-host", pairs=1)
    return case


def execution_metadata(shard, case_name="", mode="acceptance", revision="candidate"):
    execution_scope(shard, case_name, mode, revision)
    result = selection_metadata(shard, case_name)
    if mode == "worker-memory":
        result.update(execution_mode=mode, diagnostic_revision=revision,
                      diagnostic_schema="worker-memory-v1", diagnostic_status="failed",
                      scope="diagnostic", complete=False, repetitions=1, case_timeout_seconds=3600,
                      observer={"status_interval_seconds": 1, "controller_interval_seconds": 5,
                                "publication_interval_seconds": 30, "comparison_scope": "single confined worker diagnostic"},
                      expected_records=[list(row) for row in execution_records(shard, case_name, mode, revision)],
                      omitted_phases=["idle audits", "incremental edits", "paired comparisons"])
        return result
    if mode == "first-sync":
        result.update(execution_mode=mode, diagnostic_revision=revision,
                      diagnostic_schema="first-sync-v1", diagnostic_status="failed",
                      scope="diagnostic", complete=False, repetitions=1, case_timeout_seconds=3600,
                      observer={"activity_interval_seconds": 1, "controller_interval_seconds": 5,
                                "publication_interval_seconds": 30, "comparison_scope": "single diagnostic execution"},
                      expected_records=[list(row) for row in execution_records(shard, case_name, mode, revision)],
                      omitted_phases=["idle audits", "incremental edits", "reopen validation", "paired comparisons"])
        if revision == "instrumented-candidate":
            result.update(instrumented=True, batch_timing_schema="batch-attribution-v1")
            result["observer"]["comparison_scope"] = "instrumented attribution only; elapsed time includes observer waits"
    return result


def shard_inventory():
    inventory = {name: [] for name in SHARDS}
    first_idle = {"idle-10000-nanoseconds", "idle-10000-whole-seconds", "idle-80000-nanoseconds",
                  "idle-80000-whole-seconds", "idle-99300-nanoseconds"}
    for case in full_matrix():
        if case.family == "bulk":
            size = {1: "large", 4096: "medium", 65536: "tiny"}[case.count]
            shard = f"bulk-{case.mode}-{size}"
        elif case.family == "idle":
            shard = "idle-a" if case.name in first_idle else "idle-b"
        elif case.family in ("interactive", "conflict"):
            shard = "interactive"
        elif case.family in ("special", "sharing"):
            shard = "special"
        else:
            shard = case.family
        inventory[shard].append(case.name)
    inventory["guests"] = list(GUEST_CASES)
    names = [name for shard in SHARDS if shard != "guests" for name in inventory[shard]]
    required = [case.name for case in full_matrix()]
    if len(names) != len(set(names)) or set(names) != set(required):
        raise RuntimeError("shard inventory is not an exact partition of the full matrix")
    return inventory


def selected_cases(shard, case_name=""):
    if shard not in SHARDS or not isinstance(case_name, str):
        raise ValueError("Select an exact benchmark shard and case name")
    names = shard_inventory()[shard]
    if case_name and (shard == "guests" or case_name not in names):
        raise ValueError("Benchmark case must belong to the selected engine shard")
    return [case_name] if case_name else names


def expected_records(shard, case_name=""):
    selected = set(selected_cases(shard, case_name))
    records = []
    for case in full_matrix():
        if case.name not in selected:
            continue
        if case.family == "recovery" and case.variant in FAULT_POINTS:
            records.append((case.name, 0, "instrumented-candidate"))
        else:
            for pair in range(case.pairs):
                order = ("baseline", "candidate") if pair % 2 == 0 else ("candidate", "baseline")
                records.extend((case.name, pair, revision) for revision in order)
    return records


def selection_metadata(shard, case_name=""):
    names = selected_cases(shard, case_name)
    metadata = {"required_cases": names,
                "expected_records": [list(row) for row in expected_records(shard, case_name)],
                "required_guest_cases": list(GUEST_CASES) if shard == "guests" else []}
    if case_name:
        metadata.update(selection_schema="case-selection-v1", case=case_name,
                        scope="partial", complete=False,
                        omitted_cases=[name for name in shard_inventory()[shard] if name not in names],
                        full_shard_engine_rows=len(expected_records(shard)))
    return metadata
