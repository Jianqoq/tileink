//! Main-thread presentation for the Bevy primary window. Winit owns the
//! event loop. Tileink exclusively owns graphics queues and the swapchain.
use crate::{
    RenderFrame, TileinkPlugin,
    asset::SharedModel,
    render::{GameInput, GameRenderer},
    surface,
};
use bevy_app::{App, AppExit, Last, Plugin};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_window::{PrimaryWindow, RawHandleWrapper, Window};
use peniko::kurbo::Rect;
use tileink::{Canvas, NativeRenderTarget, NativeRenderer, PatternSampling};

pub use crate::WindowScene;
pub use crate::render::Overlay;
#[derive(Default, Resource)]
pub struct Presented {
    pub frames: u64,
    pub size: [u32; 2],
    pub stats: String,
}
#[derive(Default)]
pub struct TileinkWindowPlugin {
    pub validation: bool,
}
impl Plugin for TileinkWindowPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<TileinkPlugin>() {
            app.add_plugins(TileinkPlugin);
        }
        app.init_resource::<Presented>()
            .init_resource::<WindowScene>()
            .init_resource::<crate::ReconstructionSupport>()
            .add_systems(Last, present);
        app.world_mut().insert_non_send(Output {
            validation: self.validation,
            live: None,
        });
    }
}
struct Output {
    validation: bool,
    live: Option<Surface>,
}
struct Surface {
    scene: GameRenderer,
    renderer: NativeRenderer,
    host: Box<dyn surface::Host>,
    window: Entity,
    // The native handle remains valid through GPU retirement and host teardown.
    _owner: RawHandleWrapper,
}
impl Surface {
    fn new(
        window: Entity,
        owner: &RawHandleWrapper,
        size: [u32; 2],
        validation: bool,
    ) -> surface::Result<Self> {
        // SAFETY: Output is non-send. This system runs on Winit's main
        // thread and keeps the owning wrapper beyond the final presentation.
        let handle = unsafe { owner.get_handle() };
        let backend = if cfg!(feature = "dx12") {
            "dx12"
        } else if cfg!(feature = "vulkan") {
            "vulkan"
        } else {
            "metal"
        };
        let host = surface::create(backend, &handle, size, validation)?;
        let renderer = NativeRenderer::with_context(host.context(), size[0], size[1])?;
        Ok(Self {
            scene: GameRenderer::default(),
            renderer,
            host,
            window,
            _owner: owner.clone(),
        })
    }
    fn draw(
        &mut self,
        size: [u32; 2],
        input: GameInput<'_>,
        overlay: Option<&Overlay>,
        ui: &crate::ui::UiFrame,
    ) -> surface::Result<String> {
        let extent = size.map(|d| (d as f32 * input.config.settings.scale).round().max(1.) as u32);
        let image = self.scene.draw(self.host.context(), extent, input)?;
        let mut canvas = Canvas::new(size[0], size[1], 1.);
        overlay.map_or(crate::render::backdrop as fn(_, _, _), |o| o.background)(
            &mut canvas,
            size[0].into(),
            size[1].into(),
        );
        canvas
            .push_viewport(
                Rect::new(0., 0., size[0].into(), size[1].into()),
                extent.into(),
                PatternSampling::Bilinear,
                move |_| Ok(image.clone()),
            )
            .ok_or("invalid viewport")?;
        if let Some(overlay) = overlay {
            overlay.paint(&mut canvas, size);
        }
        if let Some(camera) = self.scene.camera() {
            ui.paint(
                &mut canvas,
                glam::Vec2::new(size[0] as f32, size[1] as f32),
                camera,
            );
        }
        let target = self.host.acquire(size)?;
        let target = if self.host.preserves_target() {
            NativeRenderTarget::from(&target)
        } else {
            NativeRenderTarget::transient(&target)
        };
        let usage = self.host.target_use(target)?;
        let submitted = self.renderer.render_to_target_use(&canvas, usage)?;
        self.host.present(submitted)?;
        self.host.context().check_validation()?;
        Ok(self.scene.stats().to_string())
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        if let Err(e) = self.host.finish() {
            eprintln!("Tileink presentation shutdown failed: {e}");
        }
    }
}
#[derive(bevy_ecs::system::SystemParam)]
struct Inputs<'w> {
    feedback: Option<ResMut<'w, crate::render::WaterFeedback>>,
    config: Option<Res<'w, WindowScene>>,
    frame: Res<'w, RenderFrame>,
    assets: Res<'w, Assets<SharedModel>>,
    overlay: Option<Res<'w, Overlay>>,
    ui: Res<'w, crate::ui::UiFrame>,
}
fn present(
    primary: Query<(Entity, &Window, Ref<RawHandleWrapper>), With<PrimaryWindow>>,
    inputs: Inputs,
    mut output: NonSendMut<Output>,
    mut report: ResMut<Presented>,
    mut support: ResMut<crate::ReconstructionSupport>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(config) = inputs.config else {
        output.live = None;
        return;
    };
    let Ok((entity, window, owner)) = primary.single() else {
        output.live = None;
        return;
    };
    if output
        .live
        .as_ref()
        .is_some_and(|s| s.window != entity || owner.is_changed())
    {
        output.live = None;
    }
    let size = [window.physical_width(), window.physical_height()];
    if size.contains(&0) {
        return;
    }
    let Some(model) = inputs
        .frame
        .native_model
        .as_ref()
        .or_else(|| inputs.assets.get(&config.model))
    else {
        return;
    };
    let result = (|| -> surface::Result<String> {
        if output.live.is_none() {
            let surface = Surface::new(entity, &owner, size, output.validation)?;
            *support = crate::ReconstructionSupport::query(surface.host.context());
            output.live = Some(surface);
        }
        output.live.as_mut().unwrap().draw(
            size,
            GameInput {
                model,
                frame: &inputs.frame,
                config: &config,
            },
            inputs.overlay.as_deref(),
            &inputs.ui,
        )
    })();
    match result {
        Ok(stats) => {
            if let Some(mut feedback) = inputs.feedback {
                *feedback = output.live.as_ref().unwrap().scene.water_feedback();
            }
            report.frames += 1;
            report.size = size;
            report.stats = stats;
        }
        Err(e) => {
            eprintln!("Tileink presentation failed: {e}");
            output.live = None;
            exit.write(AppExit::error());
        }
    }
}
