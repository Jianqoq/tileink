//! Native 3D rendering and Canvas presentation for Bevy applications.
pub mod asset;
pub mod camera;
mod curve;
pub use curve::CurveSegment;
mod frame;
mod particles;
pub use particles::ParticleEmitter;
pub mod native;
pub use native::{Surface3d, SurfaceMaterial};
pub use {bevy_asset, bevy_camera, bevy_image, bevy_light, bevy_math, bevy_mesh, bevy_shape};
pub mod gpu;
pub mod render;
mod sample;
pub mod settings;
pub mod ui;
use bevy_asset::Handle;
pub use frame::{Instance, MaterialOverride, ModelSegment, PointEmitter, RenderFrame, SceneObject};
pub use sample::sample;
pub use settings::{
    Denoiser, Filter, LightingMode, RayPreset, ReconstructionSupport, Settings, SuperResolution,
    Weather,
};
use std::rc::Rc;
use tileink::scene3d::pbr;
#[derive(Resource, Default)]
pub struct WindowScene {
    pub model: Handle<asset::SharedModel>,
    pub settings: Settings,
    pub lights: Vec<pbr::Light>,
    pub color_set: usize,
    pub variant: Option<usize>,
}
/// Optional main-thread environment shared with embedded views.
pub struct Environment(pub Rc<pbr::EnvironmentMap>);

use bevy_app::{App, Plugin, PostUpdate};
use bevy_ecs::prelude::*;
use bevy_transform::{TransformPlugin, TransformSystems};

#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(feature = "window")]
mod surface;
#[cfg(feature = "window")]
pub mod window;
/// Install in any Bevy App. Offscreen users read RenderFrame after PostUpdate.
pub struct TileinkPlugin;
#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
pub struct ExtractTileink;
/// Reuse the same extraction state when sampling a paused pose. Running a
/// second copy of the systems would assign unrelated motion identities.
#[derive(bevy_ecs::schedule::ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExtractFrame;
impl Plugin for TileinkPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TransformPlugin>() {
            app.add_plugins(TransformPlugin);
        }
        native::init(app);
        app.init_resource::<WindowScene>()
            .init_resource::<ReconstructionSupport>()
            .init_resource::<bevy_asset::Assets<asset::SharedModel>>()
            .init_resource::<RenderFrame>()
            .init_resource::<ui::UiFrame>()
            .add_message::<ui::UiClick>()
            .add_systems(
                ExtractFrame,
                // A game may temporarily detach its scene while switching levels.
                (
                    frame::extract,
                    native::extract.run_if(resource_exists::<WindowScene>),
                    ui::extract,
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (|world: &mut World| world.run_schedule(ExtractFrame))
                    .in_set(ExtractTileink)
                    .after(TransformSystems::Propagate),
            );
    }
}
