use super::*;

fn drive(sampler: &mut Sampler, now_ms: i64, packets: u64) -> (u64, Vec<u32>) {
    let mut kept = 0;
    let mut transitions = Vec::new();
    for _ in 0..packets {
        let decision = sampler.observe(now_ms);
        kept += u64::from(decision.keep);
        transitions.extend(decision.transition);
    }
    (kept, transitions)
}

#[test]
fn enters_mid_second_and_doubles_while_over_threshold() {
    let mut sampler = Sampler::new(10);
    let (kept, transitions) = drive(&mut sampler, 1_000, 30);
    assert_eq!(transitions, vec![2]);
    // 10 unsampled, then 1 of 2 for the remaining 20.
    assert_eq!(kept, 20);
    let (kept, transitions) = drive(&mut sampler, 2_000, 40);
    assert_eq!(sampler.ratio(), 4);
    assert!(transitions.is_empty());
    assert_eq!(kept, 10);
    let (_, transitions) = drive(&mut sampler, 3_000, 40);
    assert_eq!(sampler.ratio(), 8);
    assert!(transitions.is_empty());
}

#[test]
fn halves_back_and_emits_leave_marker() {
    let mut sampler = Sampler::new(10);
    drive(&mut sampler, 1_000, 30);
    drive(&mut sampler, 2_000, 30);
    assert_eq!(sampler.ratio(), 4);
    // The rollover judges the completed second: 2s was over, so 3s still doubles.
    let (_, transitions) = drive(&mut sampler, 3_000, 2);
    assert_eq!(sampler.ratio(), 8);
    assert!(transitions.is_empty());
    drive(&mut sampler, 4_000, 2);
    assert_eq!(sampler.ratio(), 4);
    drive(&mut sampler, 5_000, 2);
    assert_eq!(sampler.ratio(), 2);
    let (kept, transitions) = drive(&mut sampler, 6_000, 3);
    assert_eq!(sampler.ratio(), 1);
    assert_eq!(transitions, vec![1]);
    assert_eq!(kept, 3);
}

#[test]
fn ratio_is_capped() {
    let mut sampler = Sampler::new(1);
    for second in 0..20 {
        drive(&mut sampler, second * 1_000, 5);
    }
    assert_eq!(sampler.ratio(), SAMPLE_MAX_RATIO);
}
