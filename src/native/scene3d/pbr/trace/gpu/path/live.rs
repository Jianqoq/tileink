//! Real-time camera transport. Keep all samples on the device. Never wait
//! for the export integrator or transfer the HDR image through the CPU.
use super::history::{History, ROWS};
use super::reconstruction::{Camera, Filter, Plan};
use super::*;
use crate::scene3d::pbr::Frame;
use glam::Mat4;

#[derive(Default)]
pub(in crate::native::scene3d) struct Live {
    filter: Option<Filter>,
    geometry: Option<Geometry>,
    placements: Vec<(u64, Mat4)>,
    attributes: Option<Buffer>,
    shader: Option<([u32; 2], bool, ShaderPipeline)>,
    history: Option<NativeTexture>,
    previous: Vec<u8>,
    tracked: History,
    samples: u32,
    sequence: u32,
}
impl Live {
    pub(in crate::native::scene3d) const fn invalidate(&mut self) {
        self.samples = 0;
        if let Some(f) = self.filter.as_mut() {
            f.reset();
        }
    }
    pub(in crate::native::scene3d) fn mode(&self) -> Option<Mode> {
        self.filter.as_ref().map(|f| f.mode)
    }
    pub(in crate::native::scene3d) fn configure(
        &mut self,
        ctx: &NativeContext,
        plan: Plan,
        requested: Mode,
    ) -> Result<Option<u32>, NativeError> {
        if self
            .filter
            .as_ref()
            .is_none_or(|f| f.plan != plan || f.requested != requested)
        {
            self.filter = Some(Filter::new(ctx, plan, requested)?);
            self.history = None;
            self.shader = None;
            self.samples = 0;
        }
        Ok(self.filter.as_ref().and_then(Filter::rr_index))
    }
    pub(in crate::native::scene3d) fn resolve(
        &self,
        ctx: &NativeContext,
        hdr: &NativeTexture,
    ) -> Result<(NativeTexture, NativeSubmission), NativeError> {
        self.filter
            .as_ref()
            .ok_or_else(|| invalid("missing live path guides"))?
            .resolve(ctx, hdr)
    }
    pub(in crate::native::scene3d::pbr) fn rotate(&mut self, hdr: &mut NativeTexture) {
        if let Some(old) = self.history.as_mut()
            && old.size == hdr.size
            && self.samples > 0
        {
            std::mem::swap(hdr, old);
        }
    }
    pub(in crate::native::scene3d::pbr) fn draw(
        &mut self,
        scene: &Scene<'_>,
        frame: &Frame<'_>,
        atlas: &Atlas,
        lights: &[Light],
        out: &NativeTexture,
        current: Camera,
    ) -> Result<(NativeSubmission, u64), NativeError> {
        let start = std::time::Instant::now();
        let ctx = frame.ctx;
        let size = out.size;
        let [w, h] = size;
        let hardware = ctx.supports_ray_queries() && !scene.0.items.is_empty();
        let mut batch = NativeShaderBatch::new(ctx);
        let previous_samples = std::mem::take(&mut self.samples);
        let mut meshes: Vec<_> = scene.0.items.iter().map(|i| i.mesh).collect();
        meshes.sort_unstable_by_key(|m| m.1);
        meshes.dedup_by_key(|m| m.1);
        let placements: Vec<_> = scene
            .0
            .items
            .iter()
            .map(|i| (i.mesh.1, i.inverse))
            .collect();
        let same = self.placements == placements;
        let mut pool = self.geometry.take();
        let same_meshes = pool
            .as_ref()
            .is_some_and(|p| p.ids.iter().copied().eq(meshes.iter().map(|m| m.1)));
        let (pool, geo) = if same_meshes {
            let mut p = pool
                .take()
                .ok_or_else(|| invalid("missing geometry cache"))?;
            if !same && let Index::Native(prev) = &p.nodes {
                p.nodes = Index::Native(acceleration::build_with(
                    ctx,
                    &meshes,
                    scene,
                    Some(prev.clone()),
                    &[],
                )?);
            }
            let ids = p.bind(&mut batch)?;
            (p, ids)
        } else {
            Geometry::upload(ctx, &mut batch, &meshes, scene, hardware, pool.as_ref())?
        };
        let textured = !atlas.has_blocks()
            && atlas.segments.is_empty()
            && meshes.iter().all(|m| m.2.is_some());
        let mut data =
            pool.descriptors(scene, lights, Transport::Optical(textured.then_some(atlas)))?;
        let attrs = if same_meshes && let Some(b) = &self.attributes {
            NativeShaderResource(
                batch
                    .batch
                    .import_buffer(b, &[])
                    .map_err(NativeError::Recording)?,
            )
        } else {
            let mut words: Vec<_> = meshes
                .iter()
                .filter_map(|m| m.2.as_ref())
                .flat_map(|a| a.words.iter().copied())
                .collect();
            if words.is_empty() {
                words.push([0.; 4]);
            }
            let (a, id) = persistent(ctx, &mut batch, &words)?;
            self.attributes = Some(a);
            id
        };
        let offset = scene.0.nodes.len() * 2;
        let light_base = offset + ROWS * placements.len();
        let header = &frame.table[0];
        let inv = frame.camera.inverse();
        let sky = frame.sky.format == F::Rgba32Float;
        let mut control = vec![
            [header[12][0], header[12][1], header[12][2], offset as f32],
            [
                1e-6,
                if textured {
                    atlas.image.size[0] as f32
                } else {
                    0.
                },
                header[4][0],
                light_base as f32,
            ],
            [
                lights.len() as f32,
                3.,
                0.,
                frame.view.far / frame.view.near,
            ],
            Vec3::splat(header[94][2] * if sky { 1. } else { 0.2 })
                .extend(f32::from(sky))
                .to_array(),
            [w as f32, h as f32, 0., 1.],
            inv.x_axis.to_array(),
            inv.y_axis.to_array(),
            inv.w_axis.to_array(),
            header[95],
            header[96],
            [
                header[13][0],
                header[13][1],
                header[13][2],
                f32::from(header[94][1] > 0.),
            ],
            header[14],
        ];
        let filter = self
            .filter
            .as_mut()
            .ok_or_else(|| invalid("missing path configuration"))?;
        let filtered = filter.mode != Mode::Raw;
        let mut key = Vec::new();
        let mut tracked = History::default();
        let mut samples = 0;
        if filtered {
            let mut lighting = data[light_base..light_base + lights.len() * 3].to_vec();
            lighting.push(control[3]);
            lighting.extend_from_slice(&control[8..]);
            // Ocean time is continuous. Surface depth and normals reject
            // invalid history where the water moves.
            lighting[lights.len() * 3 + 1][1] = 0.;
            tracked = History::capture(
                scene
                    .0
                    .items
                    .iter()
                    .map(|i| (i.motion_id, i.mesh.1, i.inverse)),
                &data[offset..light_base],
                &lighting,
            );
            if !tracked.reproject(&self.tracked, &mut data, offset) {
                filter.reset();
            }
        } else {
            // Unfiltered accumulation has no motion vectors or history rejection.
            key.extend_from_slice(bytemuck::cast_slice(&data));
            key.extend_from_slice(bytemuck::cast_slice(&control[..5]));
            key.extend_from_slice(bytemuck::cast_slice(
                &frame.view.matrices(size)?.0.to_cols_array(),
            ));
            let mut sky_water = control[8..].to_vec();
            if sky_water[0][3] == 0. {
                sky_water[0][1] = 0.;
            }
            key.extend_from_slice(bytemuck::cast_slice(&sky_water));
            if same && key == self.previous {
                samples = previous_samples;
            }
        }
        if !filtered && self.history.is_none() {
            self.history = Some(ctx.create_texture_format(size, 1, false, F::Rgba16Float)?);
        }
        control[2][2] = f32::from_bits(frame_seed(self.sequence));
        control[4][2] = samples as f32;
        let camera = filter.camera(current, &mut control);
        if self
            .shader
            .as_ref()
            .is_none_or(|(s, hw, _)| *s != size || *hw != hardware)
        {
            self.shader = Some((
                size,
                hardware,
                pipeline(size, hardware, true, filter.mode).map_err(|e| invalid(&e.to_string()))?,
            ));
        }
        let mut bind = |t: Option<&NativeTexture>| match t {
            Some(t) => batch.import_texture(t),
            None => batch
                .batch
                .float_table([1, 1], vec![0; 16])
                .map(NativeShaderResource)
                .map_err(NativeError::Recording),
        };
        let env = bind(sky.then_some(frame.sky))?;
        let sea = bind(frame.sea)?;
        let output = batch.overwrite_texture(out)?;
        let (hist, base) = if let Some(history) = &self.history {
            (
                if samples == 0 {
                    batch.overwrite_texture(history)?
                } else {
                    batch.import_texture(history)?
                },
                output,
            )
        } else {
            filter.targets(&mut batch, output)?
        };
        let mut args = vec![
            batch.buffer(bytemuck::cast_slice(&control).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
            geo[0],
            geo[1],
            hist,
            base,
            attrs,
            batch.import_texture(&atlas.image)?,
            env,
            sea,
        ];
        filter.bind(&mut batch, &mut args)?;
        batch.record(
            &self
                .shader
                .as_ref()
                .ok_or_else(|| invalid("missing camera path kernel"))?
                .2,
            &args,
        )?;
        filter.denoise(&mut batch, &args, output, camera)?;
        let work = batch.submit()?;
        filter.commit(camera);
        self.geometry = Some(pool);
        self.tracked = tracked;
        self.previous = key;
        self.placements = placements;
        self.sequence = self.sequence.wrapping_add(1);
        self.samples = if filtered { 0 } else { (samples + 1).min(31) };

        Ok((
            work.measured(
                if filter.mode == Mode::Nrd {
                    "Camera paths + NRD"
                } else {
                    "Camera paths"
                },
                start,
                0,
            ),
            filter.bytes(),
        ))
    }
}

// A unit increment translates the entire random field one pixel left
// after the accumulation count saturates. A Weyl sequence moves adjacent
// frames apart in the 32-bit domain before the shader hashes pixel IDs.
const fn frame_seed(index: u32) -> u32 {
    index.wrapping_mul(0x9e37_79b9)
}

#[test]
fn consecutive_path_frames_do_not_slide_the_random_field_along_scanlines() {
    // The shader hashes pixel + seed. At the accumulation cap the sample
    // number no longer changes. Neighbouring pixels must not inherit one
    // another's paths even when running for many more frames.
    let mut starts = std::collections::HashSet::new();
    for frame in 31..159 {
        for pixel in 0..256 {
            assert!(starts.insert(frame_seed(frame).wrapping_add(pixel)));
        }
    }
}
