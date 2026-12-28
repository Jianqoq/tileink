//! All frame attachments are resident. The temporal pair rotates only after
//! the entire frame has been recorded. Never alias a pass input with its output.
use super::super::{
    GpuLights, GpuVisibility, Light, LightKind, Result, SamplingDevice, TraceScene, invalid,
};
use super::Denoiser;
use super::program::{Cutouts, LightingTypes, Surface};
use super::{
    Mat4, Previous, PrimaryCamera, Settings, View,
    program::{Pass, Programs},
};
use crate::native::runtime::reconstruction::nrd_sdk::Signal;
use crate::scene3d::sampling::{Domain, Sequence, Sequences, resident::texture};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeSubmission, NativeTexture};
use std::time::Instant;

pub(super) struct Input<'a> {
    pub scene: &'a dyn TraceScene,
    pub properties: Option<&'a [super::pbr::Material]>,
    pub view: View,
    pub projection: Mat4,
    pub primary: PrimaryCamera,
    pub jitter: [f32; 2],
    pub previous: Option<&'a Previous>,
    pub key: Option<Light>,
    pub settings: &'a Settings,
    pub output_size: [u32; 2],
    pub index: u32,
    pub lights: &'a GpuLights,
}

// surface.hlsli uses 14 slot bits and 10 material bits in a finite f32.
pub(super) const fn fits_compact(slots: usize, rows: usize) -> bool {
    slots <= 1 << 14 && rows > 0 && rows <= 1 << 10
}

struct Images {
    g: NativeTexture,
    reservoirs: NativeTexture,
}
impl Images {
    fn new(device: &SamplingDevice, [w, h]: [u32; 2]) -> Result<Self> {
        Ok(Self {
            g: texture(device, [3 * w, h])?,
            reservoirs: texture(device, [w, 2 * h])?,
        })
    }
}

pub(super) struct Lighting {
    programs: Programs,
    current: Images,
    previous: Images,
    direct: NativeTexture,
    ambient: NativeTexture,
    probes: Option<super::probes::Probes>,
    queue: super::probes::Work,
    base: NativeTexture,
    optics: Option<[NativeTexture; 2]>,
    rays: NativeTexture,
    color: NativeTexture,
    aa: super::reconstruction::Reconstruction,
    filters: super::denoise::Filters,
    pub(super) active: [Denoiser; 3],
}

pub(super) struct Frame<'a> {
    pub(super) size: [u32; 2],
    programs: &'a mut Programs,
    scene: super::super::Layout,
    point: Option<crate::scene3d::pbr::PointPathShader>,
    config: Res,
    raw: Res,
    geometry: Vec<Res>,
    lighting: [Res; 3],
}

impl Frame<'_> {
    pub(super) fn multi(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
    ) -> Result<()> {
        if inputs.len() != pass.inputs().len() {
            return Err(invalid("hybrid guide list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        b.record(self.programs.get(pass, self.size, self.scene, None)?, &args)?;
        Ok(())
    }
    pub(super) fn run(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        output: &NativeTexture,
    ) -> Result<Res> {
        self.run_with_filter(b, pass, inputs, None, output)
    }
    fn run_with_filter(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        filtered: Option<Res>,
        output: &NativeTexture,
    ) -> Result<Res> {
        if inputs.len() != pass.inputs().len() {
            return Err(invalid("hybrid resource list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        args.extend(filtered);
        if pass.lighting() {
            args.extend(self.lighting);
        }
        if pass.geometry() {
            args.extend_from_slice(&self.geometry);
        }
        let out = b.overwrite_texture(output)?;
        args.push(out);
        let extent = if matches!(pass, Pass::Temporal | Pass::Reconstructed) {
            output.size
        } else {
            self.size
        };
        b.record(
            self.programs.get(pass, extent, self.scene, self.point)?,
            &args,
        )?;
        Ok(out)
    }
}

impl Input<'_> {
    fn uniforms(&self, hits: &GpuVisibility, active: [Denoiser; 3]) -> Result<Vec<u8>> {
        let mut raw = vec![[0u32; 4]; super::filters::TABLE_START];
        raw[super::filters::FILTER_START..].copy_from_slice(&self.settings.filters.rows());
        let s = self.settings;
        let d = s.direct;
        let r = s.reflections.unwrap_or_default();
        let key = self.key.unwrap_or_else(|| {
            Light::new(
                LightKind::Directional {
                    direction: [0., -1., 0.],
                },
                [0.; 3],
            )
        });
        let packed = key.pack()?;
        raw[0] = [
            u32::from(self.previous.is_some()),
            d.spatial_radius.to_bits(),
            s.view as u32,
            s.indirect.levels,
        ];
        let eye = self.view.camera.inverse().w_axis.truncate();
        raw[1] = [
            self.view.near,
            self.view.far,
            self.jitter[0],
            self.jitter[1],
        ]
        .map(f32::to_bits);
        raw[2] = eye.extend(1.).to_array().map(f32::to_bits);
        let cap = 2. * (d.angular_radius * 0.5).sin().powi(2);
        raw[3] = [-packed[1][0], -packed[1][1], -packed[1][2], cap].map(f32::to_bits);
        raw[4] = [
            key.emission[0],
            key.emission[1],
            key.emission[2],
            d.angular_radius.tan(),
        ]
        .map(f32::to_bits);
        raw[5] = [
            s.occlusion.radius,
            s.occlusion.contact,
            s.occlusion.thickness,
            r.thickness,
        ]
        .map(f32::to_bits);
        raw[6] = hits.cone()?;
        raw[7..12].copy_from_slice(&hits.ray_frame()?);
        let matrix = self.primary.view_projection;
        for (base, m) in [
            (12, matrix),
            (16, self.previous.map_or(matrix, |p| p.matrix)),
        ] {
            for (i, row) in m.transpose().to_cols_array_2d().iter().enumerate() {
                raw[base + i] = row.map(f32::to_bits);
            }
        }
        raw[20] = [
            r.screen_steps,
            r.max_roughness.to_bits(),
            r.min_rate.to_bits(),
            r.transmission_layers,
        ];
        raw[21] = [
            s.indirect.spacing.to_bits(),
            s.indirect.directions,
            s.indirect.capacity,
            u32::from(s.reflections.is_some()),
        ];
        let old = self.previous.map_or(self.jitter, |p| p.jitter);
        raw[22] = [
            old[0],
            old[1],
            self.projection.x_axis.x,
            self.projection.y_axis.y,
        ]
        .map(f32::to_bits);
        raw[23] = [
            active[0] as u32,
            if s.view == super::ViewMode::ReflectionSource {
                s.specular as u32
            } else {
                active[1] as u32
            },
            u32::from(s.view == super::ViewMode::Beauty),
            active[2] as u32,
        ];
        // Screen-space colors are valid only if camera and continuation
        // rays see the same set of instances.
        raw[24][1..3].copy_from_slice(&self.output_size);
        raw[24][0] = u32::from(self.scene.opacity().transport_masks.iter().all(|m| {
            (m & super::super::CAMERA_MASK != 0) == (m & super::super::SECONDARY_MASK != 0)
        }));
        if let Some(program) = &hits.palette()?.program {
            for (row, data) in raw[25..33].iter_mut().zip(program.parameters()) {
                *row = data.map(f32::to_bits);
            }
            let table = program.table.borrow();
            raw[33][0] = table.len() as u32;
            raw[33][3] = 1;
            raw.extend_from_slice(&table);
        }
        if let Some(properties) = self.properties {
            // Compact surfaces exclude graphs, varying lobes and point programs.
            // Use the same fixed precision as the material table.
            raw.extend(
                properties
                    .iter()
                    .map(|m| [m.roughness, m.ior, m.specular, m.transmission].map(f32::to_bits)),
            );
        }
        Ok(bytemuck::cast_slice(&raw).to_vec())
    }
}

impl Lighting {
    pub fn new(device: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        let [w, h] = size;
        if w > device.context.capabilities().max_texture_dimension / 3 {
            return Err(invalid("hybrid G-buffer exceeds device limits"));
        }
        Ok(Self {
            programs: Programs::default(),
            current: Images::new(device, size)?,
            previous: Images::new(device, size)?,
            direct: texture(device, [w, h * 2])?,
            ambient: texture(device, size)?,
            probes: None,
            queue: super::probes::Work::new(device, size)?,
            base: texture(device, size)?,
            optics: None,
            rays: texture(device, size)?,
            color: texture(device, size)?,
            aa: super::reconstruction::Reconstruction::default(),
            filters: super::denoise::Filters::default(),
            active: [Denoiser::Off; 3],
        })
    }
    pub fn configure_surfaces(
        &mut self,
        device: &SamplingDevice,
        [w, h]: [u32; 2],
        compact: bool,
    ) -> Result<bool> {
        let size = [3 * w, if compact { h } else { 2 * h }];
        if self.current.g.size == size {
            return Ok(false);
        }
        // Allocate the entire new pair before invalidating the old history.
        let current = texture(device, size)?;
        let previous = texture(device, size)?;
        self.current.g = current;
        self.previous.g = previous;
        Ok(true)
    }
    pub fn bytes(&self) -> u64 {
        let bytes = |t: &NativeTexture| u64::from(t.size[0]) * u64::from(t.size[1]) * 16;
        2 * (bytes(&self.current.g) + bytes(&self.current.reservoirs))
            + bytes(&self.direct)
            + bytes(&self.ambient)
            + self.queue.bytes()
            + self.probes.as_ref().map_or(0, super::probes::Probes::bytes)
            + bytes(&self.base)
            + bytes(&self.rays)
            + self
                .optics
                .as_ref()
                .map_or(0, |pair| bytes(&pair[0]) + bytes(&pair[1]))
            + bytes(&self.color)
            + self.aa.bytes()
            + self.filters.bytes()
    }
    pub fn output(&self) -> &NativeTexture {
        self.aa.output().unwrap_or(&self.color)
    }
    pub fn fsr_version(&self) -> Option<[u32; 3]> {
        self.aa.fsr_version()
    }
    pub fn anti_aliasing(&self) -> super::AntiAliasing {
        self.aa.active()
    }
    pub fn run(
        &mut self,
        input: &Input<'_>,
        hits: &GpuVisibility,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<()> {
        let start = Instant::now();
        let (device, size) = hits.extent();
        let mut b = NativeShaderBatch::new(&device.context);
        let palette = hits.palette()?;
        let lights = input.lights;
        let set = lights.resolve_material(input.scene, Some(palette), false)?;
        let mut layout = input.scene.descriptors();
        layout.pages = palette.pages_count();
        let settings = input.settings;
        let opacity = input.scene.opacity();
        self.programs.types = LightingTypes {
            compact: input.properties.is_some(),
            surface: if !palette.standard || !palette.point_color {
                Surface::General
            } else if palette.point_dielectric {
                Surface::PointDielectric
            } else {
                Surface::PointColor
            },
            cutouts: if layout.software || !opacity.point_cutouts() {
                Cutouts::General
            } else if opacity.has_uv_table() {
                Cutouts::IndexedPoint
            } else {
                Cutouts::Point
            },
            directional: lights.directional_analytics(),
            flat_sky: lights
                .extra
                .environment
                .as_ref()
                .is_some_and(|s| s.extent == [1, 1, 0, 0]),
        };
        let mut cfg = lights.lighting_params(size);
        cfg[0][2] = set.active;
        cfg[0][3] = input.index;
        cfg[1] = [
            settings.seed,
            5,
            Sequences::uniform(Sequence::Pcg).packed(),
            0,
        ];
        cfg[4] = [
            Domain::LightChoice as u32,
            Domain::LightSurface as u32,
            u32::from(super::super::DIRECT_MASK),
            set.table_capacity(),
        ];
        cfg[5] = [
            settings.direct.candidates,
            settings.direct.history,
            settings.direct.neighbors,
            0,
        ];
        let receivers = b.import_texture(hits.hits())?;
        let config = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        // One delta emitter has no random light choice or surface sample.
        // Preserve its exact contact edges even when filtering is requested.
        let single_delta = set.active == 1
            && set.keys.analytic == 1
            && matches!(lights.source.as_slice(), [light]
                if light.radius == 0. && !matches!(light.kind, LightKind::Rectangle { .. }));
        self.active =
            self.filters
                .configure(device, size, input, set.active != 0 && !single_delta)?;
        // The third plane holds demodulated reservoir irradiance only when filtered.
        let planes = if self.active[2] == Denoiser::Off {
            2
        } else {
            3
        };
        let extent = [size[0], size[1] * planes];
        if self.direct.size != extent {
            self.direct = texture(device, extent)?;
        }
        let raw = b.buffer(input.uniforms(hits, self.active)?)?;
        let mut geometry = input.scene.bind(&mut b)?;
        palette.append(&mut b, &mut geometry)?;
        let emitters = b.import_texture(&set.data)?;
        let distribution = if set.active > 0 {
            b.import_texture(set.light_table()?)?
        } else {
            emitters
        };
        let sky = match &lights.extra.environment {
            Some(e) => b.import_texture(e.distribution(false)?)?,
            None => emitters,
        };
        let mut frame = Frame {
            size,
            programs: &mut self.programs,
            scene: layout,
            point: palette.program.as_ref().map(|p| p.source),
            config,
            raw,
            geometry,
            lighting: [emitters, distribution, sky],
        };
        let guides = self.filters.begin(&mut b, input)?;
        let (old_g, old_r) = if input.previous.is_some() {
            (
                b.import_texture(&self.previous.g)?,
                b.import_texture(&self.previous.reservoirs)?,
            )
        } else {
            (receivers, receivers)
        };
        let initial = b.overwrite_texture(&self.current.reservoirs)?;
        let mut attrs = vec![receivers, old_g, old_r, initial];
        if let Some(t) = &guides {
            attrs.extend(t.guides);
        }
        let g = frame.run(
            &mut b,
            Pass::GBuffer(guides.is_some()),
            &attrs,
            &self.current.g,
        )?;
        let signal = |i: usize| {
            guides
                .as_ref()
                .filter(|_| self.active[i] == Denoiser::Nrd)
                .map(|t| t.input)
        };
        let mut di = vec![receivers, g, initial];
        di.extend(signal(0));
        let direct = frame.run(&mut b, Pass::Direct(di.len() > 3), &di, &self.direct)?;
        let shadow = self
            .filters
            .record(&mut b, guides.as_ref(), Signal::Penumbra)?;
        let queue = self.queue.reset(&mut b)?;
        let reflect = b.overwrite_texture(&self.rays)?;
        let mut ao = vec![receivers, g, direct, queue, reflect];
        // With cascades we can reuse one RELAX pass for both diffuse signals.
        // Wait for the grid to finish before writing the shared input.
        if settings.indirect.levels == 0 {
            ao.extend(signal(2));
        }
        let ambient = frame.run_with_filter(
            &mut b,
            Pass::Ambient(shadow.is_some(), ao.len() > 5),
            &ao,
            shadow,
            &self.ambient,
        )?;
        let (grid, bounce_ray) = if settings.indirect.levels > 0 {
            let probes =
                super::probes::Probes::acquire(&mut self.probes, device, size, settings.indirect)?;
            let grid = probes.reset(&mut b)?;
            let ray = frame.run(
                &mut b,
                Pass::Probe,
                &[receivers, g, grid, queue, reflect],
                &probes.ray,
            )?;
            for level in (0..settings.indirect.levels).rev() {
                let params = b.buffer(bytemuck::bytes_of(&[level, 0, 0, 0]).to_vec())?;
                let merge = frame.programs.get(Pass::Merge, size, layout, None)?;
                b.record(merge, &[config, raw, receivers, g, grid, params])?;
            }
            (Some(grid), ray)
        } else {
            self.probes = None;
            (None, ambient)
        };
        if let (Some(grid), Some(input)) = (grid, signal(2)) {
            frame.multi(
                &mut b,
                Pass::DiffuseSignal,
                &[g, direct, ambient, receivers, grid, bounce_ray, input],
            )?;
        }
        // Ambient has consumed the transient SIGMA output.
        let diffuse = self
            .filters
            .record(&mut b, guides.as_ref(), Signal::Diffuse)?;
        let mut base_inputs = vec![g, direct, ambient, receivers];
        if let Some(grid) = grid {
            base_inputs.extend([grid, bounce_ray]);
        }
        let base = frame.run_with_filter(
            &mut b,
            Pass::Base {
                diffuse: diffuse.is_some(),
                indirect: grid.is_some(),
            },
            &base_inputs,
            diffuse,
            &self.base,
        )?;
        let (optical, resolved) = if settings.reflections.is_some() {
            if self.optics.is_none() {
                self.optics = Some([texture(device, size)?, texture(device, size)?]);
            }
            let pair = self
                .optics
                .as_ref()
                .ok_or_else(|| invalid("missing hybrid optics"))?;
            let optical = frame.run_with_filter(
                &mut b,
                Pass::Optics(diffuse.is_some()),
                &[receivers, g, base, queue, reflect],
                diffuse,
                &pair[0],
            )?;
            let resolved = if settings.view == super::ViewMode::ReflectionSource {
                // Return the actual source of each traced ray. Filtering or
                // interpolating labels would invent hits on unsampled pixels.
                reflect
            } else {
                let mut args = vec![g, reflect];
                args.extend(signal(1));
                frame.run(&mut b, Pass::Resolve(args.len() > 2), &args, &pair[1])?
            };
            (optical, resolved)
        } else {
            self.optics = None;
            (direct, base)
        };
        // Base and Optics have consumed RELAX. REBLUR can reuse its scratch images.
        let specular = self
            .filters
            .record(&mut b, guides.as_ref(), Signal::Specular)?;
        let hdr = frame.run_with_filter(
            &mut b,
            Pass::Compose(specular.is_some()),
            &[receivers, g, direct, ambient, base, optical, resolved],
            specular,
            &self.color,
        )?;
        self.aa.record(
            device,
            &mut b,
            &mut frame,
            input,
            [receivers, g, hdr, old_g],
        )?;
        jobs.push(b.submit()?.measured("Hybrid lighting", start, 0));
        std::mem::swap(&mut self.previous, &mut self.current);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::fits_compact;

    #[test]
    fn hybrid_surface_tag_requires_lossless_ids() {
        assert!(fits_compact(16384, 1024));
        assert!(!fits_compact(16385, 1));
        assert!(!fits_compact(1, 1025));
        assert!(!fits_compact(1, 0));
    }
}
