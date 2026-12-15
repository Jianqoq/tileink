//! One pressure footprint per hull quadrant. Read completed samples
//! only. Never block game simulation waiting for a particular GPU frame.
use super::*;
use tileink::scene3d::pbr::{Ocean, WaterContact};
pub(super) use tileink_runtime::bevy_tileink::render::WaterFeedback;
#[derive(Default)]
pub(super) struct Floatation {
    y: f32,
    vy: f32,
    pitch: f32,
    roll: f32,
}
impl Floatation {
    pub(super) fn step(
        &mut self,
        feedback: WaterFeedback,
        ocean: &mut Ocean,
        ship: &mut Transform,
        turn: f32,
        dt: f32,
    ) {
        let wake = ocean.wakes[0];
        let heading = ship.rotation;
        let forward = (heading * Vec3::NEG_Z).xz();
        let right = Vec2::new(-forward.y, forward.x);
        let center = ship.translation.xz();
        let points =
            [forward * 1.45, -forward * 1.45, -right * 0.78, right * 0.78].map(|d| center + d);
        let reading = feedback.0.filter(|r| {
            r.centers
                .iter()
                .zip(points)
                .all(|(a, b)| Vec2::from(*a).distance(b) < 2.5)
        });
        let [a, b, l, r] = reading.map_or([ocean.level; 4], |r| r.water.map(|s| s.height));
        let target = ((a + b + l + r) * 0.25 - ocean.level).clamp(-0.65, 0.65);
        // Critically damped heave, low-pass pitch/roll. Pose limits keep a
        // delayed sample or a narrow breaking wave from flipping the launch.
        let t = dt.min(0.05);
        self.vy += (42. * (target - self.y) - 12.96 * self.vy) * t;
        self.y += self.vy * t;
        let blend = 1. - (-6. * t).exp();
        self.pitch += (((a - b) / 2.9).clamp(-0.16, 0.16) - self.pitch) * blend;
        self.roll += (((r - l) / 1.56).clamp(-0.2, 0.2) - turn * 0.08 - self.roll) * blend;
        ship.translation.y = ocean.level + 0.08 + self.y;
        ship.rotation =
            heading * Quat::from_rotation_x(self.pitch) * Quat::from_rotation_z(self.roll);
        ocean.coast.contacts = points.map(|pos| WaterContact {
            center: pos.to_array(),
            bottom: ship.translation.y - 0.44,
            radius: 0.83,
            velocity: [wake.velocity[0], self.vy, wake.velocity[1]],
            resistance: 0.42,
        });
    }
}
#[test]
fn buoyancy_responds_to_completed_samples_only_at_the_hull() {
    use tileink::scene3d::pbr::{WaterReadings, WaterSample};
    let mut hull = Floatation::default();
    let mut ocean = Ocean::default();
    let mut ship = Transform::default();
    hull.step(WaterFeedback(None), &mut ocean, &mut ship, 0., 0.016);
    let sample = WaterFeedback(Some(WaterReadings {
        time: 0.,
        centers: ocean.coast.contacts.map(|c| c.center),
        water: [0.45, 0.1, 0.1, 0.4].map(|height| WaterSample {
            height,
            ..Default::default()
        }),
    }));
    for _ in 0..80 {
        ship.rotation = Quat::IDENTITY;
        hull.step(sample, &mut ocean, &mut ship, 0., 0.016);
    }
    assert!(hull.y > 0.23 && hull.pitch > 0. && hull.roll > 0.);
    ship.translation.x = 500.;
    for _ in 0..80 {
        ship.rotation = Quat::IDENTITY;
        hull.step(sample, &mut ocean, &mut ship, 0., 0.016);
    }
    assert!(hull.y.abs() < 0.005);
}
// The island mesh tapers from r=38 at -6 m to r=35 at +0.35 m.
// Stream only banks intersecting the simulation tile, even when ashore.
pub(super) fn bathymetry(
    helm: Res<Helm>,
    shores: Query<(&Transform, &Shore)>,
    mut window: ResMut<tileink_runtime::bevy_tileink::WindowScene>,
) {
    let coast = &mut window.settings.ocean.coast;
    coast.focus = helm.position.to_array();
    coast.banks.fill(Default::default());
    let near = shores.iter().filter(|(p, s)| {
        p.translation.xz().distance_squared(helm.position) < (s.radius + 68.).powi(2)
    });
    for (bank, (pose, shore)) in coast.banks.iter_mut().zip(near) {
        let slope = 6.35 / 3.;
        *bank = tileink::scene3d::pbr::Bank {
            center: pose.translation.xz().to_array(),
            radius: (shore.radius - (6. + pose.translation.y) / slope).max(0.),
            slope,
        };
    }
}
