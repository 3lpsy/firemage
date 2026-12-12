use crate::alias::{available_alias, available_alias_at};
use std::collections::HashSet;

#[test]
fn basename_and_first_free_suffix_are_stable() {
    let mut used = HashSet::new();
    assert_eq!(available_alias("/catalog/vmlinux", &used), "vmlinux");
    used.extend(["vmlinux".into(), "vmlinux-1".into(), "vmlinux-3".into()]);
    assert_eq!(available_alias("vmlinux", &used), "vmlinux-2");
}

/// Dots, spaces and unicode become dashes, and every result passes the alias rule.
#[test]
fn derived_aliases_follow_the_rule_and_fit() {
    let used = HashSet::new();
    assert_eq!(available_alias("vmlinux-6.1", &used), "vmlinux-6-1");
    assert_eq!(
        available_alias("ubuntu 22.04.ext4", &used),
        "ubuntu-22-04-ext4"
    );
    let long = format!("{}.{}", "a".repeat(62), "b".repeat(10));
    let base = available_alias(&long, &used);
    assert_eq!(base, "a".repeat(62));
    let next = available_alias(&long, &HashSet::from([base]));
    assert_eq!(next, "a".repeat(61) + "-1");
    for alias in [&next, &available_alias("ééé", &used)] {
        firemage_wire::ensure_alias("kernel alias", alias).unwrap();
    }
    assert_eq!(available_alias("ééé", &used), "file");
}

/// A catalog kernel named like a lowercase UUID never gets an ID-shaped alias.
#[test]
fn an_id_shaped_basename_takes_a_suffix() {
    let uuid = "0b4e8a2c-1f0d-4c4e-9a59-6f1d2b3c4d5e";
    assert_eq!(available_alias(uuid, &HashSet::new()), format!("{uuid}-1"));
}

#[test]
fn timestamp_follows_the_2048th_suffix_and_avoids_timestamp_collisions() {
    let now = "2026-09-11T12:34:56.123456789Z"
        .parse::<chrono::DateTime<chrono::Utc>>()
        .unwrap();
    let mut used = HashSet::from(["kernel".into()]);
    used.extend((1..2048).map(|number| format!("kernel-{number}")));
    assert_eq!(available_alias_at("kernel", &used, now), "kernel-2048");
    used.insert("kernel-2048".into());
    assert_eq!(
        available_alias_at("kernel", &used, now),
        "20260911T123456123456789Z"
    );
    used.insert("20260911T123456123456789Z".into());
    assert_eq!(
        available_alias_at("kernel", &used, now),
        "20260911T123456123456790Z"
    );
}
