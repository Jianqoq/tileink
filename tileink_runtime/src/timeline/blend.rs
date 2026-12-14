//! Phase-synchronized one-dimensional blend trees. Each state's recorded
//! keys are its zero input. Children may themselves be blend states.
use super::*;
#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
pub struct Branch {
    pub threshold: f32,
    pub track: usize,
}
#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
pub struct Marker {
    pub time: f32,
    pub name: String,
}
#[derive(Message, Debug, Clone)]
pub struct AnimationEvent {
    pub entity: Entity,
    pub state: usize,
    pub name: String,
    pub seconds: f32,
}
impl Animator {
    pub(super) fn validate_tree(&self) -> Result<()> {
        ensure!(self.tracks.len() <= 1024, "too many states");
        for t in &self.tracks {
            let mut prev = 0.;
            for b in &t.blend {
                ensure!(
                    b.track < self.tracks.len() && b.threshold > prev && b.threshold <= 1.,
                    "invalid branch or unordered blend thresholds"
                );
                prev = b.threshold;
            }
            let mut last = 0.;
            for m in &t.markers {
                ensure!(
                    m.time >= last && m.time <= t.duration && !m.name.trim().is_empty(),
                    "invalid marker or event order"
                );
                last = m.time;
            }
        }
        fn visit(
            a: &Animator,
            i: usize,
            memo: &mut [Option<usize>],
            level: usize,
        ) -> Result<usize> {
            ensure!(level <= 12, "blend graph is cyclic or deeper than 12");
            if let Some(height) = memo[i] {
                return Ok(height);
            }
            let mut height = 1;
            for b in &a.tracks[i].blend {
                height = height.max(1 + visit(a, b.track, memo, level + 1)?);
            }
            ensure!(height <= 12, "blend tree too deep");
            memo[i] = Some(height);
            Ok(height)
        }
        let mut memo = vec![None; self.tracks.len()];
        for i in 0..self.tracks.len() {
            visit(self, i, &mut memo, 1)?;
        }
        Ok(())
    }
    /// Sample only the two branches bracketing the parameter. Each child
    /// uses normalized parent phase even if the durations differ.
    pub fn sample(&self, state: usize, seconds: f32, parameter: f32, rest: Transform) -> Transform {
        let Some(t) = self.tracks.get(state) else {
            return rest;
        };
        if !parameter.is_finite() || !seconds.is_finite() || t.duration <= 0. {
            return rest;
        }
        self.sample_node(
            state,
            (seconds / t.duration).clamp(0., 1.),
            parameter.clamp(0., 1.),
            rest,
            0,
        )
    }
    fn sample_node(&self, i: usize, phase: f32, x: f32, rest: Transform, level: u8) -> Transform {
        if level >= 12 {
            return rest;
        }
        let Some(t) = self.tracks.get(i) else {
            return rest;
        };
        let child = |b: &Branch| self.sample_node(b.track, phase, x, rest, level + 1);
        let k = t.blend.partition_point(|b| b.threshold <= x);
        let (left, lo) = if k == 0 {
            (t.sample(phase * t.duration).unwrap_or(rest), 0.)
        } else {
            let b = &t.blend[k - 1];
            (child(b), b.threshold)
        };
        if let Some(right) = t.blend.get(k)
            && x > lo
        {
            return mix(left, child(right), (x - lo) / (right.threshold - lo));
        }
        left
    }
}
#[test]
fn nested_phase_blends_validate_and_remap_after_remove() -> Result<()> {
    let mut a = Animator::default();
    for k in 1..=2 {
        let mut t = Track::new(k.to_string());
        t.duration = k as f32;
        t.record(0., Transform::IDENTITY);
        t.record(t.duration, Transform::from_xyz(4. * k as f32, 0., 0.));
        a.tracks.push(t);
        a.tracks[k - 1].blend.push(Branch {
            threshold: 1.,
            track: k,
        });
    }
    a.validate()?;
    assert_eq!(
        a.sample(0, 0.5, 0.5, Transform::IDENTITY).translation.x,
        1.5
    );
    a.tracks[2].blend.push(Branch {
        threshold: 1.,
        track: 0,
    });
    assert!(a.validate().is_err());
    a.tracks[2].blend.clear();
    assert!(a.remove(1));
    assert!(a.tracks[0].blend.is_empty());
    a.validate()
}
