use glam::{Vec2, Vec3};
use tileink::scene3d::View;

/// Orbit about a fitted bounding sphere. Distances and pan rates scale with
/// scene units so a model authored in millimetres behaves like one in metres.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    bevy_ecs::prelude::Component,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Orbit {
    pub center: Vec3,
    pub radius: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}
const FOV: f32 = std::f32::consts::FRAC_PI_4;
impl Orbit {
    pub fn fit((center, radius): (Vec3, f32), aspect: f32) -> Self {
        let angle = ((FOV * 0.5).tan() * aspect.clamp(0.01, 1.)).atan();
        Self {
            center,
            radius,
            yaw: 0.48,
            pitch: 0.25,
            distance: radius * 1.08 / angle.sin(),
        }
    }
    pub fn rotate(&mut self, delta: Vec2) {
        self.yaw -= delta.x * 0.009;
        self.pitch = (self.pitch + delta.y * 0.009).clamp(-1.56, 1.56);
    }
    pub fn zoom(&mut self, steps: f32) {
        self.distance =
            (self.distance * (-0.14 * steps).exp()).clamp(self.radius * 0.01, self.radius * 1000.);
    }
    fn direction(&self) -> Vec3 {
        let (s, c) = self.yaw.sin_cos();
        let (y, p) = self.pitch.sin_cos();
        Vec3::new(s * p, y, c * p)
    }
    pub fn pan(&mut self, delta: Vec2, height: f32) {
        let dir = self.direction();
        let right = Vec3::Y.cross(dir).normalize();
        self.center += (-delta.x * right + delta.y * dir.cross(right))
            * (2. * (FOV * 0.5).tan() * self.distance / height.max(1.));
    }
    pub fn view(self, light: Vec3) -> View {
        View {
            camera: glam::camera::rh::view::look_at_mat4(
                self.center + self.direction() * self.distance,
                self.center,
                Vec3::Y,
            ),
            near: (self.distance - self.radius * 4.).max(self.radius * 0.001),
            far: self.distance + self.radius * 50.,
            vertical_fov: FOV,
            light,
        }
    }
}
#[test]
fn keeps_poles_and_extreme_zoom_finite() {
    let mut camera = Orbit::fit((Vec3::ZERO, 1.), 0.5);
    camera.rotate(Vec2::splat(10000.));
    for step in [-10000., 10000.] {
        camera.zoom(step);
        camera.pan(Vec2::splat(1.), 100.);
        let view = camera.view(Vec3::Z);
        assert!(view.camera.is_finite() && view.near > 0. && view.far > view.near);
    }
}
