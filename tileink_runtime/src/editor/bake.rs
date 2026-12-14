//! A bake owns a snapshot and uses a private native queue on its worker.
//! Static and interactive probes use the same GPU visibility and radiance
//! kernels. No window, ECS reference or device handle crosses threads.
mod geometry;
use super::Studio;
use anyhow::{Result, ensure};
use bevy_tileink::{Instance, RenderFrame, asset::SharedModel, settings::Baked};
use glam::Vec3;
use std::sync::Arc;
use tileink::scene3d::pbr::{Light, trace};
use tileink::{NativeBackend, NativeContext, NativeContextOptions};
pub struct Bake {
    backend: NativeBackend,
    view: tileink::scene3d::View,
    sky: Vec3,
    panorama: Option<tileink::scene3d::pbr::EnvironmentMap>,
    clouds: Option<tileink::scene3d::pbr::CloudLayer>,
    atmosphere: Option<(tileink::scene3d::pbr::Atmosphere, Vec3)>,
    ocean: tileink::scene3d::pbr::Ocean,
    segments: Arc<[SharedModel]>,
    poses: std::collections::HashMap<u32, tileink::scene3d::deform::Pose>,
    color_set: usize,
    model: SharedModel,
    instances: Vec<Instance>,
    lights: Vec<Light>,
    variant: Option<usize>,
    revision: u64,
}
pub struct Capture {
    field: Arc<Baked>,
    revision: u64,
    model: SharedModel,
}
impl Studio {
    pub fn baked(&self) -> Option<&Arc<Baked>> {
        self.scene.world().resource::<RenderFrame>().baked.as_ref()
    }
    pub fn clear_bake(&mut self) {
        if self.baked().is_some() {
            self.edit(None, |s| {
                s.scene.app.world_mut().resource_mut::<RenderFrame>().baked = None
            });
            self.reset_history();
        }
    }
    pub fn prepare_bake(&mut self) -> Bake {
        self.scene.update();
        self.update_bounds(&self.world());
        let frame = self.scene.world().resource::<RenderFrame>();
        // Snapshot creation is infallible. Validate the capture before
        // either asynchronous job consumes its lighting.
        let (cfg, clouds) = self
            .settings
            .weather_at(frame.elapsed)
            .map_or((self.settings, None), |(cfg, layer)| (cfg, Some(layer)));
        let toward = cfg.sunlight();
        let mut irradiance = Vec3::splat(cfg.intensity);
        if (cfg.sky || cfg.ocean.enabled) && self.environment_map.is_none() {
            irradiance = cfg.atmosphere.sunlight(toward.y, irradiance);
        }
        let mut lights = vec![Light::Directional { toward, irradiance }];
        let bounds = self
            .gpu
            .as_ref()
            .and_then(|g| g.bounds(frame))
            .unwrap_or(self.bounds);
        lights.extend(cfg.additional_lights(bounds, &self.lights, &frame.lights));
        Bake {
            view: self.camera.view(toward),
            sky: Vec3::splat(cfg.environment),
            panorama: self.environment_map.as_deref().cloned(),
            clouds,
            atmosphere: ((cfg.sky || cfg.ocean.enabled) && self.environment_map.is_none())
                .then_some((cfg.atmosphere, Vec3::splat(cfg.intensity))),
            ocean: tileink::scene3d::pbr::Ocean {
                time: cfg.ocean.time + frame.elapsed,
                ..cfg.ocean
            },
            segments: frame.segments.clone(),
            poses: frame.poses.clone(),
            color_set: self.color_set,
            backend: self.gpu.as_ref().map_or_else(
                || {
                    if cfg!(feature = "dx12") {
                        NativeBackend::Dx12
                    } else if cfg!(feature = "vulkan") {
                        NativeBackend::Vulkan
                    } else {
                        NativeBackend::Metal
                    }
                },
                |g| g.ctx.backend(),
            ),
            model: self.model.clone(),
            instances: frame.instances.clone(),
            lights,
            variant: self.variant,
            revision: self.history.revision,
        }
    }
    pub fn commit_bake(&mut self, capture: Capture) -> Result<()> {
        ensure!(
            capture.revision == self.history.revision
                && std::ptr::eq(&*capture.model, &*self.model),
            "scene changed while baking"
        );
        ensure!(
            self.model.materials.len() <= capture.field.view(self.settings).material_capacity(),
            "baked probes exceed material table capacity"
        );
        self.edit(None, |s| {
            s.scene.app.world_mut().resource_mut::<RenderFrame>().baked = Some(capture.field)
        });
        self.reset_history();
        Ok(())
    }
}
impl Bake {
    /// Four GPU bounces. Creating the private device on this thread keeps
    /// kernel compilation, queue retirement and readback off the UI thread.
    pub fn integrate(self, side: u32) -> Result<Capture> {
        ensure!((2..=8).contains(&side), "choose 2 to 8 probes per axis");
        let ctx = self.device()?;
        let result = self.integrate_on(&ctx, side, 4)?;
        ctx.check_validation().map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(result)
    }
    /// Headless hosts can reuse a long-lived device and set their own
    /// quality budget without a renderer, window or render loop.
    pub fn integrate_on(self, ctx: &NativeContext, side: u32, bounces: u32) -> Result<Capture> {
        ensure!(
            (2..=8).contains(&side) && (1..=16).contains(&bounces),
            "invalid probe or bounce count"
        );
        ensure!(self.clouds.is_some(), "invalid capture weather");
        let field = self.with_geometry(ctx, false, |scene| {
            let (lo, hi) = scene
                .bounds()
                .ok_or_else(|| anyhow::anyhow!("no visible static surfaces to bake"))?;
            let pad = Vec3::splat((hi - lo).max_element().max(0.001) * 0.1);
            let (min, max) = (lo - pad, hi + pad);
            let texels = scene
                .bake(ctx, &self.lights, min, max, side, bounces)
                .map_err(|e| anyhow::anyhow!("GPU bake failed: {e}"))?;
            Ok(Arc::new(Baked {
                min: min.to_array(),
                max: max.to_array(),
                side,
                texels,
            }))
        })?;
        Ok(Capture {
            field,
            revision: self.revision,
            model: self.model,
        })
    }
    fn device(&self) -> Result<NativeContext> {
        let options = NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: std::env::var_os("TILEINK_TEST_VALIDATION").is_some(),
        };
        NativeContext::new(self.backend, &options)
            .map_err(|e| anyhow::anyhow!("{} bake unavailable: {e}", self.backend))
    }
    /// Trace the frozen scene from the editor camera, independently
    /// of the window and its interactive GPU history. Return linear RGBA.
    pub fn trace_on(
        &self,
        ctx: &NativeContext,
        size: [u32; 2],
        samples: u32,
        bounces: u32,
    ) -> Result<Vec<[f32; 4]>> {
        ensure!(
            !size.contains(&0) && (1..=65536).contains(&samples) && (1..=64).contains(&bounces),
            "invalid path settings"
        );
        let clouds = self
            .clouds
            .ok_or_else(|| anyhow::anyhow!("invalid capture weather"))?;
        // Keep the base level and both mip tails within the device atlas.
        let limit = ctx.capabilities().max_texture_dimension.min(16384);
        let mut edge = 4096;
        while self
            .images()
            .map(|img| {
                let [w, h] = img.size();
                u64::from(w.min(edge)) * u64::from(h.min(edge))
            })
            .sum::<u64>()
            * 2
            + 65536
            > u64::from(limit).pow(2)
        {
            ensure!(edge > 1, "too many textures for the offline atlas");
            edge /= 2;
        }
        let images = self
            .images()
            .map(|img| {
                let mut level = 0;
                while level + 1 < img.level_count()
                    && img.size().into_iter().max().unwrap_or(0) >> level > edge
                {
                    level += 1;
                }
                let pixels = img.rgba8(level)?;
                Ok(if pixels.width().max(pixels.height()) <= edge {
                    pixels
                } else {
                    image::imageops::resize(
                        &pixels,
                        pixels.width().min(edge),
                        pixels.height().min(edge),
                        image::imageops::FilterType::Triangle,
                    )
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let (atlas, upload) = tileink::scene3d::pbr::Atlas::upload(
            ctx,
            images
                .iter()
                .map(|i| ([i.width(), i.height()], i.as_raw().as_slice())),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        upload.wait().map_err(|e| anyhow::anyhow!("{e}"))?;
        drop(images);
        self.with_geometry(ctx, true, |scene| {
            scene
                .path_trace_world(
                    ctx,
                    &self.lights,
                    trace::PathOptions {
                        size,
                        view: self.view,
                        sky: self.sky,
                        samples,
                        bounces,
                        ..Default::default()
                    },
                    Some(&atlas),
                    trace::PathWorld {
                        panorama: self.panorama.as_ref(),
                        atmosphere: self.atmosphere,
                        clouds,
                        ocean: self.ocean,
                    },
                )
                .map_err(|e| anyhow::anyhow!("camera path tracing failed: {e}"))
        })
    }
    pub fn trace(&self, size: [u32; 2], samples: u32, bounces: u32) -> Result<Vec<[f32; 4]>> {
        let ctx = self.device()?;
        let image = self.trace_on(&ctx, size, samples, bounces)?;
        ctx.check_validation().map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(image)
    }
}
