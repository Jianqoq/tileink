//! Look for recurrence at any phase. Never drop startup or off-phase samples.
pub const PERIOD: usize = 1024;
const SLOW_US: f64 = 500.0;

#[derive(Debug, PartialEq)]
pub struct Summary {
    pub slow: usize,
    pub median: f64,
    pub max: f64,
    pub first: Option<usize>,
    pub phase_hits: usize,
    pub opportunities: usize,
}

impl Summary {
    pub fn recurring(&self) -> bool {
        // A broadly slow workload should not be classified as a single recurring phase.
        self.phase_hits >= 4
            && self.phase_hits * 2 >= self.opportunities
            && self.phase_hits * 2 > self.slow
    }
}

pub fn summarize(mut us: Vec<f64>) -> Summary {
    let mut phases = [0usize; PERIOD];
    let mut slow = 0;
    for (i, &time) in us.iter().enumerate() {
        if time > SLOW_US {
            phases[i % PERIOD] += 1;
            slow += 1;
        }
    }
    let phase_hits = *phases.iter().max().unwrap();
    let phase = phases.iter().position(|&hits| hits == phase_hits).unwrap();
    let opportunities = (phase..us.len()).step_by(PERIOD).count();
    let first = (phase..us.len())
        .step_by(PERIOD)
        .find(|&i| us[i] > SLOW_US)
        .map(|i| i + 1);
    us.sort_unstable_by(f64::total_cmp);
    let median = (us[(us.len() - 1) / 2] + us[us.len() / 2]) * 0.5;
    Summary {
        slow,
        median,
        max: *us.last().unwrap(),
        first,
        phase_hits,
        opportunities,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_shifted_spikes_with_unrelated_outliers() {
        for first in [1, 1016, 1017, 1024] {
            let mut us = vec![8.4; 8 * PERIOD];
            for i in (first - 1..us.len()).step_by(PERIOD) {
                us[i] = 1700.;
            }
            us[57] = 2300.;
            let s = summarize(us);
            assert!(s.recurring());
            assert_eq!(
                (s.slow, s.first, s.phase_hits, s.opportunities),
                (9, Some(first), 8, 8)
            );
            assert_eq!(s.max, 2300.);
        }
    }

    #[test]
    fn isolated_spikes_are_reported_separately() {
        let mut us = vec![5.; 8 * PERIOD + 1];
        for i in [0, 1025, 2050, 3075, 8192] {
            us[i] = 1000.;
        }
        let s = summarize(us);
        assert!(!s.recurring());
        assert_eq!((s.slow, s.phase_hits, s.opportunities), (5, 2, 9));
        assert_eq!(s.median, 5.);
    }

    #[test]
    fn consistently_slow_calls_have_no_dominant_phase() {
        let s = summarize(vec![900.; 8 * PERIOD]);
        assert!(!s.recurring());
        assert_eq!(s.slow, 8 * PERIOD);
    }

    #[test]
    fn zero_events_have_no_first_occurrence() {
        let s = summarize(vec![3., 7., 5., 500.]);
        assert!(!s.recurring());
        assert_eq!((s.median, s.first, s.slow), (6., None, 0));
    }
}
