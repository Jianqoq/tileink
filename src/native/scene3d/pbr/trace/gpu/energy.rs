//! Attenuate old bounced radiance once when sources dim. Keep irradiance,
//! intensity and emissive radiance separate. Their units cannot be added.
use super::{Light, Scene, Vec3, Workflow};

#[derive(Default, Clone, Copy)]
pub(in crate::native::scene3d::pbr::trace) struct SourceEnergy([Vec3; 3]);

impl SourceEnergy {
    pub(in crate::native::scene3d::pbr::trace) fn measure(
        scene: &Scene<'_>,
        lights: &[Light],
    ) -> Self {
        let mut power = [Vec3::ZERO; 3];
        for light in lights {
            match *light {
                Light::Directional { irradiance, .. } => power[0] += irradiance,
                Light::Point { intensity, .. } | Light::Spot { intensity, .. } => {
                    power[1] += intensity;
                }
            }
        }
        for object in &scene.0.items {
            let m = object.material;
            power[2] += if m.workflow == Workflow::Unlit {
                Vec3::from_slice(&m.color)
            } else {
                Vec3::from(m.emissive) * m.emissive_strength
            };
        }
        Self(power)
    }
    /// A surviving group may still account for all of the indirect light.
    /// Use the most conservative ratio and never amplify old samples.
    pub(in crate::native::scene3d::pbr::trace) fn history_gain(self, old: Self) -> Vec3 {
        self.0
            .into_iter()
            .zip(old.0)
            .map(|(now, then)| {
                Vec3::select(
                    then.cmpgt(Vec3::ZERO),
                    now / then.max(Vec3::splat(f32::MIN_POSITIVE)),
                    Vec3::ZERO,
                )
            })
            .fold(Vec3::ZERO, Vec3::max)
            .min(Vec3::ONE)
    }
}

#[test]
fn unequal_sources_keep_surviving_bounces_and_extinguish_dark_channels() {
    let a = SourceEnergy([Vec3::ONE, Vec3::ONE, Vec3::ZERO]);
    let b = SourceEnergy([Vec3::X, Vec3::Y * 0.4, Vec3::ZERO]);
    assert_eq!(b.history_gain(a), Vec3::new(1., 0.4, 0.));
    assert_eq!(a.history_gain(b), Vec3::new(1., 1., 0.));
}
