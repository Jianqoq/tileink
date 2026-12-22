//! Per-camera transport controls. The serializable description belongs to
//! the project. GPU histories and SDK instances stay on the render thread.
use bevy_ecs::prelude::Component;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use tileink::scene3d::{
    pbr::{DirectLighting, RaySettings},
    sampling::scene::*,
};

#[derive(Component, Clone, Copy, Debug)]
#[require(bevy_transform::components::Transform)]
pub struct RayLight(pub Light);
impl RayLight {
    pub(crate) fn extract(self, m: Mat4) -> Light {
        let point = |p: [f32; 3]| m.transform_point3(Vec3::from(p)).to_array();
        let vector = |v: [f32; 3]| m.transform_vector3(Vec3::from(v));
        let axis = |v| vector(v).normalize_or_zero().to_array();
        let kind = match self.0.kind {
            LightKind::Directional { direction } => LightKind::Directional {
                direction: axis(direction),
            },
            LightKind::Point { position } => LightKind::Point {
                position: point(position),
            },
            LightKind::Spot {
                position,
                direction,
                inner_angle,
                outer_angle,
            } => LightKind::Spot {
                position: point(position),
                direction: axis(direction),
                inner_angle,
                outer_angle,
            },
            LightKind::Rectangle {
                center,
                edge_u,
                edge_v,
            } => LightKind::Rectangle {
                center: point(center),
                edge_u: vector(edge_u).to_array(),
                edge_v: vector(edge_v).to_array(),
            },
        };
        Light { kind, ..self.0 }
    }
}
macro_rules! options {
    ($($name:ident {$($choice:ident),+})+) => {$(
        #[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
        pub enum $name {$($choice),+}
    )+};
}
options! {
    Mode{Off,Hybrid,Path}
    GeometryMode{Tileink,RtxMegaGeometry}
    TopLevel{Standard,Partitioned}
    Pattern{Independent,Stratified,Adaptive,BlueNoise}
    Cache{Native,Orca}
    Denoise{Off,Reblur,Relax,RR}
    Model{Default,D,E,F}
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PathReuse {
    pub max_history: u8,
    pub spatial_reuse: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    pub mode: Mode,
    pub geometry: GeometryMode,
    pub top_level: TopLevel,
    /// Independent of the acceleration structure. Original is lossless.
    pub continuous_lod: bool,
    pub lod_error_pixels: f32,
    pub lod_cache_mib: u32,
    pub deferred_direct: bool,
    /// Opt-in compensated path termination in Path and Deferred Hybrid.
    pub path_roulette: bool,
    /// Strongest throughput channel that guarantees continuation.
    pub roulette_threshold: f32,
    /// Spatial strength for diffuse GI, reflection and transmission.
    pub indirect_denoise: [f32; 3],
    /// Local and Wavefront are mutually exclusive schedules.
    pub local_paths: bool,
    pub wavefront: bool,
    pub path_guiding: bool,
    pub secondary_motion: Option<bool>,
    pub joint_mis: bool,
    pub caustic_branches: u32,
    pub samples: u32,
    pub bounces: u32,
    pub sampling: Pattern,
    /// Predicted standard error of log2(1 + luminance) after early stopping.
    pub adaptive_target_error: f32,
    /// Reuse one stratified Path sample. None preserves independent tracing.
    pub restir_pt: Option<PathReuse>,
    pub cache: Cache,
    pub orca_seed_percent: f32,
    pub orca_voxel_size: f32,
    pub denoise: Denoise,
    pub model: Model,
    pub caustics: bool,
    pub environment: [f32; 3],
    pub exposure: f32,
    /// Optional white directional emitter along the scene sky direction.
    pub key: f32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Off,
            geometry: GeometryMode::Tileink,
            top_level: TopLevel::Standard,
            continuous_lod: false,
            lod_error_pixels: 0.25,
            lod_cache_mib: 64,
            deferred_direct: false,
            path_roulette: false,
            roulette_threshold: RaySettings::DEFAULT_ROULETTE_THRESHOLD,
            indirect_denoise: [0.; 3],
            path_guiding: false,
            secondary_motion: None,
            joint_mis: true,
            caustic_branches: 2,
            local_paths: false,
            wavefront: false,
            samples: 1,
            bounces: 4,
            sampling: Pattern::Stratified,
            adaptive_target_error: GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR,
            restir_pt: None,
            cache: Cache::Native,
            orca_seed_percent: RadianceCache::DEFAULT_ORCA_SEED_PERCENT,
            orca_voxel_size: RadianceCache::DEFAULT_ORCA_VOXEL_SIZE,
            denoise: Denoise::Off,
            model: Model::Default,
            caustics: false,
            environment: [0.18; 3],
            exposure: 0.,
            key: 0.,
        }
    }
}
impl Options {
    pub fn valid(&self) -> bool {
        !(self.local_paths && self.wavefront)
            && (!self.continuous_lod
                || (self.lod_error_pixels.is_finite() && self.lod_error_pixels >= 0.))
            && (1..=65536).contains(&self.samples)
            && self
                .indirect_denoise
                .iter()
                .all(|x| (0.0..=1.0).contains(x))
            && self.roulette_threshold.is_normal()
            && (0.0..=1.0).contains(&self.roulette_threshold)
            && self.adaptive_target_error.is_finite()
            && self.adaptive_target_error >= 0.
            && matches!(self.caustic_branches, 2 | 4)
            && self.bounces <= 32
            && self.key.is_finite()
            && self.key >= 0.
            && (-20.0..=20.0).contains(&self.exposure)
            && self.environment.iter().all(|c| c.is_finite() && *c >= 0.)
            && self.restir_pt.is_none_or(|pt| {
                (pt.spatial_reuse || pt.max_history != 0)
                    && (self.mode == Mode::Off
                        || self.settings().is_some_and(RaySettings::supports_restir_pt))
            })
            && (self.cache == Cache::Native
                || (self.orca_seed_percent > 0.
                    && self.orca_seed_percent <= 100.
                    && self.orca_voxel_size > 0.
                    && self.orca_voxel_size.is_normal()
                    && self.orca_voxel_size.recip().is_normal()
                    && (self.orca_seed_percent == 100.
                        || self.mode == Mode::Off
                        || self.settings().is_some_and(|v| v.supports_orca()))))
    }
    pub fn settings(self) -> Option<RaySettings> {
        Some(RaySettings {
            geometry: match self.geometry {
                GeometryMode::Tileink => RayGeometry::Tileink,
                GeometryMode::RtxMegaGeometry => RayGeometry::RtxMegaGeometry,
            },
            tlas: TlasPolicy {
                mode: match self.top_level {
                    TopLevel::Standard => TlasMode::Standard,
                    TopLevel::Partitioned => TlasMode::Partitioned,
                },
                ..Default::default()
            },
            mode: match self.mode {
                Mode::Off => return None,
                Mode::Path => TransportMode::Path,
                Mode::Hybrid => TransportMode::Hybrid,
            },
            direct_lighting: if self.deferred_direct {
                DirectLighting::Deferred
            } else {
                DirectLighting::Integrated
            },
            schedule: if self.local_paths {
                PathSchedule::Local
            } else if self.wavefront {
                PathSchedule::Wavefront
            } else {
                PathSchedule::Megakernel
            },
            // A live view owns temporal history across consecutive renders.
            single_frame: false,
            samples: self.samples,
            indirect_denoise: self.indirect_denoise,
            path_roulette: self.path_roulette,
            roulette_threshold: self.roulette_threshold,
            adaptive_target_error: self.adaptive_target_error,
            bounces: self.bounces,
            caustics: self.caustics,
            path_guiding: self.path_guiding,
            secondary_motion: self.secondary_motion,
            joint_mis: self.joint_mis,
            caustic_branches: self.caustic_branches,
            environment: self.environment,
            exposure: self.exposure,
            sampling: match self.sampling {
                Pattern::Independent => PathSampling::Independent,
                Pattern::Stratified => PathSampling::Stratified,
                Pattern::Adaptive => PathSampling::Adaptive,
                Pattern::BlueNoise => PathSampling::BlueNoise,
            },
            restir_pt: self.restir_pt.map(|p| RestirPtEnhanced {
                spatial_reuse: p.spatial_reuse,
                max_history: u32::from(p.max_history),
            }),
            cache: match self.cache {
                Cache::Native => RadianceCache::Native,
                Cache::Orca => RadianceCache::Orca {
                    seed_percent: self.orca_seed_percent,
                    voxel_size: self.orca_voxel_size,
                },
            },
            filter: match self.denoise {
                Denoise::Off => None,
                Denoise::Reblur => Some(RayFilter::Reblur),
                Denoise::Relax => Some(RayFilter::Relax),
                Denoise::RR => Some(RayFilter::RayReconstruction(match self.model {
                    Model::Default => RayModel::Default,
                    Model::D => RayModel::D,
                    Model::E => RayModel::E,
                    Model::F => RayModel::F,
                })),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ray_geometry_defaults_and_round_trips() {
        let mut options: Options = serde_json::from_str(r#"{"mode":"Hybrid"}"#).unwrap();
        assert_eq!(options.settings().unwrap().geometry, RayGeometry::Tileink);
        assert_eq!(options.settings().unwrap().tlas, TlasPolicy::default());
        assert!(!options.continuous_lod);
        options.lod_error_pixels = f32::NAN;
        assert!(options.valid());
        options.continuous_lod = true;
        assert!(!options.valid());
        options.lod_error_pixels = -0.1;
        assert!(!options.valid());
        options.lod_error_pixels = 0.;
        assert!(options.valid());
        options.lod_error_pixels = 0.125;
        options.lod_cache_mib = 0;
        options.top_level = TopLevel::Partitioned;
        assert_eq!(options.settings().unwrap().tlas.mode, TlasMode::Partitioned);
        options.geometry = GeometryMode::RtxMegaGeometry;
        let restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(
            restored.settings().unwrap().tlas.mode,
            TlasMode::Partitioned
        );
        assert!(restored.continuous_lod);
        assert_eq!(restored.lod_error_pixels, 0.125);
        assert_eq!(restored.lod_cache_mib, 0);
        assert_eq!(
            restored.settings().unwrap().geometry,
            RayGeometry::RtxMegaGeometry
        );
    }
    #[test]
    fn realtime_rr_keeps_temporal_history_in_both_camera_modes() {
        for mode in [Mode::Hybrid, Mode::Path] {
            let options = Options {
                mode,
                denoise: Denoise::RR,
                ..Options::default()
            };
            let settings = options.settings().unwrap();
            assert!(!settings.single_frame);
            assert!(matches!(
                settings.filter,
                Some(RayFilter::RayReconstruction(_))
            ));
        }
    }

    #[test]
    fn camera_defaults_and_invalid_combinations() {
        let mut v: Options = serde_json::from_str("{}").unwrap();
        assert!(v.valid() && v.settings().is_none());
        assert_eq!(
            v.adaptive_target_error,
            GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR
        );
        v.mode = Mode::Path;
        assert_eq!(
            v.orca_seed_percent,
            RadianceCache::DEFAULT_ORCA_SEED_PERCENT
        );
        v.cache = Cache::Orca;
        assert!(!v.valid());
        v.local_paths = true;
        v.orca_seed_percent = 3.;
        assert!(v.valid());
        v.path_roulette = true;
        assert!(v.valid() && v.settings().unwrap().path_roulette);
        v.path_roulette = false;
        assert_eq!(
            v.settings().unwrap().cache,
            RadianceCache::Orca {
                seed_percent: 3.,
                voxel_size: RadianceCache::DEFAULT_ORCA_VOXEL_SIZE,
            }
        );
        assert_eq!(
            serde_json::from_str::<Options>(&serde_json::to_string(&v).unwrap()).unwrap(),
            v
        );
        v.orca_seed_percent = 0.;
        assert!(!v.valid());
        v.orca_seed_percent = 3.;
        v.orca_voxel_size = f32::INFINITY;
        assert!(!v.valid());
        v.orca_voxel_size = 0.125;
        v.path_guiding = true;
        assert!(!v.valid());
        v.orca_seed_percent = 100.;
        assert!(v.valid());
        v.path_guiding = false;
        v.cache = Cache::Native;
        v.adaptive_target_error = f32::NAN;
        assert!(!v.valid());
        v.adaptive_target_error = -0.01;
        assert!(!v.valid());
        v.adaptive_target_error = 0.005;
        assert_eq!(v.settings().unwrap().adaptive_target_error, 0.005);
        v.denoise = Denoise::RR;
        v.model = Model::F;
        assert_eq!(
            v.settings().unwrap().filter,
            Some(RayFilter::RayReconstruction(RayModel::F))
        );
        assert_eq!(
            serde_json::from_str::<Options>(&serde_json::to_string(&v).unwrap()).unwrap(),
            v
        );
        v.bounces = 0;
        assert!(v.valid());
        v.samples = 0;
        assert!(!v.valid());
    }
    #[test]
    fn local_schedule_round_trips_and_old_projects_keep_their_schedule() {
        let mut v: Options = serde_json::from_str(r#"{"mode":"Hybrid"}"#).unwrap();
        assert_eq!(v.settings().unwrap().schedule, PathSchedule::Megakernel);
        v = serde_json::from_str(r#"{"mode":"Path","wavefront":true}"#).unwrap();
        assert_eq!(v.settings().unwrap().schedule, PathSchedule::Wavefront);
        v.local_paths = true;
        assert!(!v.valid());
        v.wavefront = false;
        for mode in [Mode::Path, Mode::Hybrid] {
            v.mode = mode;
            let saved: Options = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
            assert!(saved.valid());
            assert_eq!(saved.settings().unwrap().schedule, PathSchedule::Local);
        }
    }

    #[test]
    fn hybrid_lighting_is_opt_in_and_respects_the_transport_budget() {
        let mut v = Options {
            mode: Mode::Hybrid,
            ..Default::default()
        };
        assert_eq!(
            v.settings().unwrap().direct_lighting,
            DirectLighting::Integrated
        );
        v.deferred_direct = true;
        assert!(!v.settings().unwrap().path_roulette);
        assert_eq!(
            v.roulette_threshold,
            RaySettings::DEFAULT_ROULETTE_THRESHOLD
        );
        v.path_roulette = true;
        v.roulette_threshold = 0.;
        assert!(!v.valid());
        v.roulette_threshold = 0.03125;
        let saved: Options = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
        assert!(saved.settings().unwrap().path_roulette);
        assert_eq!(saved.settings().unwrap().roulette_threshold, 0.03125);
        assert_eq!(
            v.settings().unwrap().direct_lighting,
            DirectLighting::Deferred
        );
        assert!(v.settings().unwrap().supports_deferred_direct());
        v.indirect_denoise = [1., 0.25, 0.];
        assert_eq!(v.settings().unwrap().indirect_denoise, v.indirect_denoise);
        v.indirect_denoise[2] = f32::NAN;
        assert!(!v.valid());
        v.indirect_denoise[2] = 0.;
        v.samples = 5;
        assert!(!v.settings().unwrap().supports_deferred_direct());
    }

    #[test]
    fn lights_follow_hierarchy_and_visibility() {
        use crate::RenderFrame;
        use bevy_ecs::{prelude::*, schedule::Schedule};
        use bevy_transform::components::GlobalTransform;
        let mut world = World::new();
        world.init_resource::<RenderFrame>();
        let parent = world
            .spawn(bevy_camera::visibility::Visibility::Hidden)
            .id();
        let entity = world
            .spawn((
                ChildOf(parent),
                GlobalTransform::from_translation(Vec3::X),
                RayLight(Light::new(
                    LightKind::Point {
                        position: Vec3::Y.to_array(),
                    },
                    [1.; 3],
                )),
            ))
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(crate::frame::extract);
        schedule.run(&mut world);
        assert!(world.resource::<RenderFrame>().lights.is_empty());
        world
            .entity_mut(parent)
            .remove::<bevy_camera::visibility::Visibility>();
        schedule.run(&mut world);
        assert_eq!(
            world.resource::<RenderFrame>().lights[0].kind,
            LightKind::Point {
                position: [1., 1., 0.]
            }
        );
        world.despawn(entity);
        schedule.run(&mut world);
        assert!(world.resource::<RenderFrame>().lights.is_empty());
    }
}
