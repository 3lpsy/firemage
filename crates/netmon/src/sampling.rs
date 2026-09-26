//! Per-second packet sampling for flow accounting (pcap and nflog are never sampled).
use crate::limits::SAMPLE_MAX_RATIO;

pub struct Sampler {
    threshold: u64,
    second: i64,
    count: u64,
    ratio: u32,
    index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Account this packet (scaled by `ratio`).
    pub keep: bool,
    pub ratio: u32,
    /// `Some(n)` when sampling starts (n > 1) or stops (1); the caller emits a marker.
    pub transition: Option<u32>,
}

impl Sampler {
    pub fn new(threshold: u64) -> Self {
        Self {
            threshold,
            second: i64::MIN,
            count: 0,
            ratio: 1,
            index: 0,
        }
    }

    pub fn ratio(&self) -> u32 {
        self.ratio
    }

    /// Counts one packet at `now_ms`; the ratio doubles per second over the threshold and halves under it.
    pub fn observe(&mut self, now_ms: i64) -> Decision {
        let second = now_ms.div_euclid(1000);
        let mut transition = None;
        if second != self.second {
            if self.count > self.threshold {
                self.ratio = (self.ratio * 2).min(SAMPLE_MAX_RATIO);
            } else if self.ratio > 1 {
                self.ratio /= 2;
                if self.ratio == 1 {
                    transition = Some(1);
                }
            }
            self.second = second;
            self.count = 0;
            self.index = 0;
        }
        self.count += 1;
        if self.ratio == 1 && self.count > self.threshold {
            self.ratio = 2;
            self.index = 0;
            transition = Some(2);
        }
        let keep = self.ratio == 1 || self.index.is_multiple_of(self.ratio);
        self.index = self.index.wrapping_add(1);
        Decision {
            keep,
            ratio: self.ratio,
            transition,
        }
    }
}

#[cfg(test)]
mod tests {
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
}
