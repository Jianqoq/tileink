//! Exercise two views in flight on one queue. Check both outputs against
//! cold renders after repeatedly suspending and changing the view resources.
use super::{device::DemoResult, workload::view};
use tileink::{scene3d::*, *};

const SIZES: [[u32; 2]; 4] = [[320, 180], [193, 127], [128, 192], [241, 135]];
struct Pane {
    renderer: Renderer3D,
    target: NativeTexture,
    size: [u32; 2],
}

impl Pane {
    fn new(ctx: &NativeContext, size: [u32; 2]) -> DemoResult<Self> {
        Ok(Self {
            renderer: Renderer3D::new(ctx),
            target: ctx.create_texture(size[0], size[1])?,
            size,
        })
    }

    fn submit(
        &mut self,
        ctx: &NativeContext,
        scene: &Scene3D<'_>,
        light: Lighting<'_>,
        step: usize,
    ) -> DemoResult<SceneFrame> {
        let size = SIZES[(step / 13) % SIZES.len()];
        if self.size != size {
            self.target = ctx.create_texture(size[0], size[1])?;
            self.size = size;
        }
        let camera = view((step as f32 * 0.1).sin() * 2.);
        let shadows = (step / 7).is_multiple_of(2);
        let settings = RenderSettings {
            max_error_pixels: 1.,
            surface_budget: Some(attachment_bytes(size, shadows)?),
            allow_shadow_fallback: true,
        };
        if step.is_multiple_of(29) {
            let paused = scene.render(
                &mut self.renderer,
                &self.target,
                [0, size[1]],
                camera,
                light,
                settings,
            )?;
            if !paused.submissions.is_empty() || paused.stats.surface_bytes != 0 {
                return Err("suspended view submitted work".into());
            }
            return Ok(paused);
        }
        let frame = scene.render(
            &mut self.renderer,
            &self.target,
            size,
            camera,
            light,
            settings,
        )?;
        if frame.stats.shadows != shadows
            || Some(frame.stats.surface_bytes) != settings.surface_budget
        {
            return Err("unexpected quality or storage for this budget".into());
        }
        Ok(frame)
    }

    fn verify(
        &mut self,
        ctx: &NativeContext,
        scene: &Scene3D<'_>,
        light: Lighting<'_>,
        step: usize,
    ) -> DemoResult {
        self.submit(ctx, scene, light, step)?.wait()?;
        let mut fresh = Self::new(ctx, self.size)?;
        fresh.submit(ctx, scene, light, step)?.wait()?;
        let image = self.target.readback()?.readback()?;
        if image.pixels != fresh.target.readback()?.readback()?.pixels
            || image.pixels.iter().all(|&p| p == 0)
        {
            return Err("resumed view differs from a fresh render or is empty".into());
        }
        Ok(())
    }
}

pub fn run(
    ctx: &NativeContext,
    scene: &Scene3D<'_>,
    mut light: Lighting<'_>,
    cycles: usize,
) -> DemoResult {
    let mut a = Pane::new(ctx, SIZES[0])?;
    let mut b = Pane::new(ctx, SIZES[1])?;
    light.shadow = Some(ShadowMap {
        center: Vec3::new(0., 0., -7.),
        radius: 18.,
        bias: 0.001,
    });
    let mut peak = None;
    let mut snapshots = Vec::new();
    let mut suspended = 0;
    let mut fallback = 0;
    for cycle in 0..cycles {
        let left = a.submit(ctx, scene, light, cycle)?;
        let right = b.submit(ctx, scene, light, cycle + 19)?;
        let used = ctx.memory_usage().map(|m| m.used_bytes);
        peak = peak.max(used);
        if (cycle + 1).is_multiple_of(cycles.div_ceil(4)) || cycle + 1 == cycles {
            snapshots.push(used);
        }
        for frame in [left, right] {
            if frame.submissions.is_empty() {
                suspended += 1;
            } else if !frame.stats.shadows {
                fallback += 1;
            }
            frame.wait()?;
        }
    }
    a.verify(ctx, scene, light, 1)?;
    b.verify(ctx, scene, light, 22)?;
    ctx.check_validation()?;
    println!(
        "{}",
        serde_json::json!({
            "backend": format!("{:?}", ctx.backend()), "cycles": cycles,
            "views": 2, "paused": suspended, "fallback": fallback,
            "sampled_peak_bytes": peak, "quarter_samples_bytes": snapshots,
            "budget_bytes": ctx.memory_usage().map(|m| m.budget_bytes),
            "matches_fresh": true,
        })
    );
    Ok(())
}
