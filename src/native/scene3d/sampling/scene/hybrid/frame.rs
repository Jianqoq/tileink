//! Frame graph for independent direct, visibility, indirect and optical signals.
//! Every cross-stage dependency is an explicit resource in the native batch.
use super::{
    super::{GpuLights, GpuVisibility, Layout, material::CausticMaterial, paths::scratch},
    Denoiser, Light, Mat4, Result, SamplingDevice, Settings, View, ViewMode, World,
    caustic_observer, denoise, invalid, pbr,
    probes::Grid,
    program::{
        CAUSTIC_GUIDE_SIDE, Cutouts, LightingTypes, OPTICAL_LIGHT_BUCKETS, OPTICAL_LIGHT_EXTENT,
        OPTICAL_LIGHT_SLOTS, OpticalPass, Pass, Programs, Proposals, Surface, SurfaceLayout,
    },
    reconstruction::{OpticalGuides, Reconstruction},
    tree::Box3,
    view::History,
};
use crate::native::runtime::{buffer::Buffer, reconstruction::nrd_sdk::Signal};
use crate::scene3d::sampling::resident::texture;
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeSubmission, NativeTexture,
};
use std::time::Instant;

const SEPARATE_POINT_CAUSTIC_GUIDE: u32 = 8;

// The bound only guides emission. The cosine proposal keeps support when
// device-updated geometry has no current host-side bound.
fn photon_target(
    world: &dyn super::super::TraceScene,
    selected: impl Fn(usize) -> bool,
) -> Option<[f32; 4]> {
    let mut target: Option<Box3> = None;
    for instance in world.instances() {
        if !selected(instance.material) || instance.policy.mask == 0 {
            continue;
        }
        let mesh = &world.meshes()[instance.slot];
        let [low, high] = match &mesh.pose {
            Some(pose) => pose.bounds.get()?,
            None => mesh.local_bounds,
        };
        let bounds = Box3 { low, high }.world(instance.model).ok()?;
        target = Some(target.map_or(bounds, |b| b.union(bounds)));
    }
    let bounds = target?;
    let center = 0.5 * bounds.low + 0.5 * bounds.high;
    let radius = (bounds.high - center).length() + center.abs().max_element() * (8. * f32::EPSILON);
    (radius.is_finite() && radius > 0.).then_some(center.extend(radius).to_array())
}

pub(super) struct Input<'a> {
    pub settings: &'a Settings,
    pub world: World<'a>,
    pub lights: &'a GpuLights,
    pub index: u32,
    pub key: Option<Key>,
    pub view: View,
    pub projection: Mat4,
    pub vp: Mat4,
    pub jitter: [f32; 2],
    pub previous: Option<&'a History>,
    pub stable_probes: bool,
    pub stationary_eye: bool,
    pub output_size: [u32; 2],
}

/// A dedicated primary-light signal. A baked daylight key reuses the
/// analytic shadow path only at the camera hit. Secondary paths still see
/// the complete environment and its original proposal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum KeySource {
    Analytic,
    Daylight,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    pub toward: glam::Vec3,
    pub irradiance: glam::Vec3,
    pub radius: f32,
    pub source: KeySource,
}
impl Key {
    pub fn analytic(lamp: Light, radius: f32) -> Option<Self> {
        let super::LightKind::Directional { direction } = lamp.kind else {
            return None;
        };
        Some(Self {
            toward: -glam::Vec3::from_array(direction).normalize(),
            irradiance: glam::Vec3::from_array(lamp.emission),
            radius,
            source: KeySource::Analytic,
        })
    }
}

pub(super) const fn fits_compact(slots: usize, rows: usize) -> bool {
    slots > 0 && slots <= 16384 && rows > 0 && rows <= 1024
}
impl SurfaceLayout {
    pub const fn select(slots: usize, rows: usize, constant: bool) -> Self {
        if !fits_compact(slots, rows) {
            Self::Full
        } else if constant {
            Self::Constant
        } else {
            Self::Tagged
        }
    }
    pub const fn extent(self, [w, h]: [u32; 2]) -> [u32; 2] {
        [
            3 * w,
            h + if matches!(self, Self::Full) {
                h
            } else {
                (2 * h).div_ceil(3)
            },
        ]
    }
}

struct Optical {
    reflected: NativeTexture,
    transmitted: NativeTexture,
    resolved: NativeTexture,
    color: NativeTexture,
    psr: Option<NativeTexture>,
}
impl Optical {
    fn allocate(device: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        let image = || texture(device, size);
        Ok(Self {
            reflected: image()?,
            transmitted: image()?,
            resolved: image()?,
            color: image()?,
            psr: None,
        })
    }
}

struct Indirect {
    rays: NativeTexture,
    irradiance: NativeTexture,
    history: Option<ProbeHistory>,
}
struct ProbeHistory {
    banks: [Buffer; 2],
    bytes: u32,
    next: usize,
    valid: bool,
}
impl ProbeHistory {
    fn allocate(device: &SamplingDevice, bytes: u32) -> Result<Self> {
        let buffer =
            || Buffer::new(&device.context.adapter, bytes as usize).map_err(NativeError::Recording);
        Ok(Self {
            banks: [buffer()?, buffer()?],
            bytes,
            next: 0,
            valid: false,
        })
    }
}
struct Surfaces {
    format: SurfaceLayout,
    g: [NativeTexture; 2],
    reservoirs: [NativeTexture; 2],
}
impl Surfaces {
    fn allocate(device: &SamplingDevice, size: [u32; 2], format: SurfaceLayout) -> Result<Self> {
        let pair = |dim| -> Result<_> { Ok([texture(device, dim)?, texture(device, dim)?]) };
        Ok(Self {
            format,
            g: pair(format.extent(size))?,
            reservoirs: pair([size[0], 2 * size[1]])?,
        })
    }
    fn advance(&mut self) {
        self.g.swap(0, 1);
        self.reservoirs.swap(0, 1);
    }
}
pub(super) struct Pipeline {
    programs: Programs,
    surfaces: Option<Surfaces>,
    pool: Option<NativeTexture>,
    di: NativeTexture,
    highlights: NativeTexture,
    sun: NativeTexture,
    visibility: NativeTexture,
    gi: Option<Indirect>,
    optics: Option<Optical>,
    base: NativeTexture,
    peak_scratch: u64,
    filters: denoise::Filters,
    pub active: [Denoiser; 3],
    pub aa: Reconstruction,
    casters: super::shadow_motion::Casters,
    confidence: Option<NativeTexture>,
}

// A frame borrows the live geometry and light table by handle only. The
// batch retains the actual GPU leases across asynchronous submission.
pub(super) struct Frame<'a> {
    programs: &'a mut Programs,
    pub size: [u32; 2],
    layout: Layout,
    material: Option<pbr::PointPathShader>,
    features: LightingTypes,
    separate_optical_media: bool,
    table: Res,
    constants: [[u32; 4]; 8],
    config: Res,
    lights: [Res; 3],
    ambient_sky: Option<Res>,
    pool: Option<Res>,
    optical_light_grid: Option<Res>,
    world: Vec<Res>,
    grid: Option<[Res; 2]>,
}

impl Frame<'_> {
    fn dispatch(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        size: [u32; 2],
        args: &[Res],
        target: Option<Res>,
        layer: Option<u32>,
    ) -> Result<()> {
        if pass.buffer_only() != target.is_none() || args.len() != pass.slots().len() {
            return Err(invalid("wrong hybrid pass resources"));
        }
        let code = self
            .programs
            .obtain(pass, size, self.layout, self.material, self.features)?;
        let features = self.features.for_pass(pass);
        let uniform = if let Some(i) = layer {
            let mut block = self.constants;
            block[5][0] = i;
            b.buffer(bytemuck::bytes_of(&block).to_vec())?
        } else {
            self.config
        };
        let mut inputs = vec![uniform, self.table];
        inputs.extend_from_slice(args);
        if features.optical_light_density {
            inputs.push(
                self.optical_light_grid
                    .ok_or_else(|| invalid("missing optical light grid"))?,
            );
        }
        if pass.grid() {
            inputs.extend(self.grid.ok_or_else(|| invalid("missing split grid"))?);
        }
        if pass.scene() {
            let [emitters, importance, sky] = self.lights;
            let sampled_sky = if features.daylight {
                self.ambient_sky
                    .ok_or_else(|| invalid("missing daylight sky"))?
            } else {
                sky
            };
            inputs.extend([emitters, importance, sampled_sky]);
            if features.proposals == Proposals::Pool {
                inputs.push(
                    self.pool
                        .ok_or_else(|| invalid("missing hybrid proposals"))?,
                );
            }
            if features.daylight && matches!(pass, Pass::GBuffer(_)) {
                inputs.push(sky);
            }
            inputs.extend_from_slice(&self.world);
        }
        inputs.extend(target);
        b.record(code, &inputs)
    }
    pub fn multi(&mut self, b: &mut NativeShaderBatch, pass: Pass, args: &[Res]) -> Result<()> {
        self.dispatch(b, pass, self.size, args, None, None)
    }
    pub fn run(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        args: &[Res],
        target: &NativeTexture,
    ) -> Result<Res> {
        let dims = if matches!(
            pass,
            Pass::Temporal | Pass::Reconstructed(..) | Pass::Samples
        ) {
            target.size
        } else {
            self.size
        };
        let output = b.overwrite_texture(target)?;
        self.dispatch(b, pass, dims, args, Some(output), None)?;
        Ok(output)
    }
    fn signal(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        src: &[Res],
        nrd: &denoise::Filters,
        bindings: Option<&denoise::Bindings>,
        signal: Signal,
        confidence: Option<Res>,
    ) -> Result<Res> {
        let t = bindings.ok_or_else(|| invalid("NRD has no active guide set"))?;
        let [motion, normals, depth] = t.guides;
        let mut args = [t.input; 10];
        let mut count = src.len() + 4;
        args[..src.len()].copy_from_slice(src);
        args[src.len()..count].copy_from_slice(&[motion, normals, depth, t.input]);
        if let Some(guide) = confidence {
            args[count] = guide;
            count += 1;
        }
        self.multi(b, pass, &args[..count])?;
        let separate_medium =
            self.separate_optical_media && matches!(pass, Pass::Resolve(true, true, ..));
        nrd.record(b, bindings, signal, confidence, separate_medium)?
            .ok_or_else(|| invalid("missing requested NRD output"))
    }
    fn integrate(
        &mut self,
        b: &mut NativeShaderBatch,
        geom: [Res; 2],
        grid: Grid,
        gi: &Indirect,
        stable: bool,
    ) -> Result<Res> {
        let layers = grid.tile[2];
        let (state, previous) = if let Some(h) = &gi.history {
            let state = b
                .batch
                .overwrite_buffer(&h.banks[h.next])
                .map(Res)
                .map_err(NativeError::Recording)?;
            let previous = (h.valid && stable)
                .then(|| b.batch.import_buffer(&h.banks[1 - h.next], &[]).map(Res))
                .transpose()
                .map_err(NativeError::Recording)?;
            (state, previous)
        } else {
            (scratch(b, grid.extent[1] as usize)?, None)
        };
        self.grid = Some([scratch(b, grid.extent[0] as usize)?, state]);
        self.dispatch(b, Pass::Clear, grid.clear(), &[], None, None)?;
        self.multi(b, Pass::Seed, &geom)?;
        for level in 0..layers {
            self.dispatch(
                b,
                Pass::Ascend,
                grid.probes(level),
                &geom[..1],
                None,
                Some(level),
            )?;
        }
        for level in (0..layers).rev() {
            self.dispatch(
                b,
                Pass::Descend,
                grid.probes(level),
                &geom[..1],
                None,
                Some(level),
            )?;
        }
        let ray = self.run(b, Pass::Probe(!self.features.scattering), &geom, &gi.rays)?;
        self.multi(b, Pass::Deposit, &[geom[0], geom[1], ray])?;
        for level in (0..layers).rev() {
            self.dispatch(
                b,
                Pass::Merge,
                grid.cones(level),
                &geom[..1],
                None,
                Some(level),
            )?;
        }
        let args = [geom[0], previous.unwrap_or(geom[0])];
        self.dispatch(
            b,
            Pass::Convolve(previous.is_some()),
            grid.octahedra(),
            &args[..=usize::from(previous.is_some())],
            None,
            None,
        )?;
        self.run(b, Pass::Lookup, &geom, &gi.irradiance)
    }

    fn trace_caustics(
        &mut self,
        b: &mut NativeShaderBatch,
        geom: [Res; 2],
        bytes: usize,
    ) -> Result<Res> {
        let photons = scratch(b, bytes)?;
        self.multi(b, Pass::CausticClear, &[photons])?;
        if self.constants[5][3] != 0 {
            let guides = 1 + u32::from(self.constants[4][1] & SEPARATE_POINT_CAUSTIC_GUIDE != 0);
            self.dispatch(
                b,
                Pass::CausticPilot,
                [CAUSTIC_GUIDE_SIDE, CAUSTIC_GUIDE_SIDE * guides],
                &[photons],
                None,
                None,
            )?;
            self.dispatch(b, Pass::CausticPrefix, [guides, 1], &[photons], None, None)?;
        }
        self.dispatch(
            b,
            Pass::CausticTrace,
            [512, 512],
            &[geom[0], geom[1], photons],
            None,
            None,
        )?;
        Ok(photons)
    }
}

impl Pipeline {
    pub fn new(device: &SamplingDevice, [w, h]: [u32; 2]) -> Result<Self> {
        let image = || texture(device, [w, h]);
        Ok(Self {
            programs: Programs::default(),
            surfaces: None,
            pool: None,
            di: image()?,
            highlights: image()?,
            sun: texture(device, [w, 2 * h])?,
            visibility: image()?,
            gi: None,
            optics: None,
            base: image()?,
            peak_scratch: 0,
            filters: denoise::Filters::default(),
            active: [Denoiser::Off; 3],
            aa: Reconstruction::default(),
            casters: super::shadow_motion::Casters::default(),
            confidence: None,
        })
    }
    pub fn output(&self) -> &NativeTexture {
        self.aa
            .output()
            .unwrap_or_else(|| self.optics.as_ref().map_or(&self.base, |o| &o.color))
    }
    pub fn invalidate_probes(&mut self) {
        if let Some(history) = self.gi.as_mut().and_then(|gi| gi.history.as_mut()) {
            history.valid = false;
        }
    }
    pub fn bytes(&self) -> u64 {
        let bytes = |t: &NativeTexture| u64::from(t.size[0]) * u64::from(t.size[1]) * 16;
        let per_pixel =
            6 + if self.gi.is_some() { 2 } else { 0 } + if self.optics.is_some() { 4 } else { 0 };
        self.surfaces
            .as_ref()
            .map_or(0, |s| 2 * (bytes(&s.g[0]) + bytes(&s.reservoirs[0])))
            + self.pool.as_ref().map_or(0, bytes)
            + self
                .optics
                .as_ref()
                .and_then(|o| o.psr.as_ref())
                .map_or(0, bytes)
            + per_pixel * bytes(&self.base)
            + self.peak_scratch
            + self.aa.bytes()
            + self.filters.bytes()
            + self.confidence.as_ref().map_or(0, |t| bytes(t) / 4)
    }
    fn ensure(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        cfg: &Settings,
        pooled: bool,
        format: SurfaceLayout,
    ) -> Result<()> {
        match (cfg.indirect.levels, &self.gi) {
            (0, _) => self.gi = None,
            (_, None) => {
                self.gi = Some(Indirect {
                    rays: texture(device, size)?,
                    irradiance: texture(device, size)?,
                    history: None,
                });
            }
            _ => (),
        }
        if cfg.reflections.is_none() {
            self.optics = None;
        } else if self.optics.is_none() {
            self.optics = Some(Optical::allocate(device, size)?);
        }
        if !pooled {
            self.pool = None;
        } else if self.pool.is_none() {
            self.pool = Some(texture(device, [256, 768])?);
        }
        if self.surfaces.as_ref().is_none_or(|s| s.format != format) {
            self.surfaces = Some(Surfaces::allocate(device, size, format)?);
        }
        Ok(())
    }

    pub fn render(
        &mut self,
        input: &Input<'_>,
        hits: &GpuVisibility,
        jobs: &mut Vec<NativeSubmission>,
    ) -> Result<()> {
        let start = Instant::now();
        let (device, size) = hits.extent();
        let cfg = input.settings;
        let palette = hits.hybrid_palette()?;
        let world = input.world.bound();
        let lights = input.lights.resolve_material(world, Some(palette), false)?;
        let mut layout = world.descriptors();
        layout.pages = palette.pages_count();
        let grid = Grid::for_view(cfg.indirect, size)?;
        self.peak_scratch = u64::from(grid.extent[0]) + u64::from(grid.extent[1]);
        let sampled = lights.active > input.isolated();
        self.active = self.filters.configure(device, size, input, sampled)?;
        let [shadows, specular, diffuse] = self.active;
        let sky_source = input.lights.extra.environment.as_ref();
        let daylight = if input
            .key
            .is_some_and(|key| key.source == KeySource::Daylight)
        {
            Some(
                sky_source
                    .ok_or_else(|| invalid("missing daylight source"))?
                    .daylight_ambient()?,
            )
        } else {
            None
        };
        let sky_fraction = daylight.map_or(1., |(_, fraction)| fraction);
        let mut uniforms =
            input.uniforms(hits, palette, &lights, grid, self.active, sky_fraction)?;
        let mesh_end = lights.keys.meshes.last().map_or(0, |(_, range)| range.end);
        let optical_light_target = (mesh_end > lights.keys.analytic
            && layout.meshes != 0
            && !layout.opacity
            && !layout.nee_exclusions
            && !palette.has_thin_glass
            && cfg.view == ViewMode::Beauty
            && cfg.indirect.levels > 0
            && cfg.reflections.is_some_and(|options| {
                options.transmission_layers > 0
                    && options.max_optical_bounces.is_none_or(|b| b.get() >= 3)
            })
            && palette.no_scattering
            && !palette.has_dispersion)
            .then(|| {
                photon_target(world, |material| {
                    palette
                        .rough_glass_rows
                        .get(material)
                        .copied()
                        .unwrap_or(false)
                })
            })
            .flatten();
        let clear = cfg.reflections.is_some_and(|r| r.clear_caustics);
        let has_point = clear
            && input.lights.source.iter().any(|lamp| {
                lamp.radius == 0.
                    && lamp.emission != [0.; 3]
                    && matches!(lamp.kind, super::LightKind::Point { .. })
            });
        let allow_caustics = cfg.indirect.levels != 0
            && matches!(cfg.view, ViewMode::Beauty | ViewMode::Indirect)
            && cfg.reflections.is_some_and(|r| r.transmission_layers > 0)
            && (palette.has_dispersion || clear)
            && palette.has_clear_glass
            && palette.no_scattering
            && (mesh_end > lights.keys.analytic || has_point);
        let caustic_glass = if allow_caustics {
            world
                .instances()
                .iter()
                .filter(|i| i.policy.mask != 0)
                .fold(0u32, |mask, instance| {
                    let mode = palette
                        .caustic_glass_rows
                        .get(instance.material)
                        .copied()
                        .unwrap_or(CausticMaterial::Off);
                    if mode == CausticMaterial::Clear && !clear {
                        mask
                    } else {
                        mask | mode as u32
                    }
                })
        } else {
            0
        };
        let caustic = caustic_glass != 0;
        let caustic_bytes = if caustic {
            uniforms.settings[5][2] = mesh_end.max(lights.keys.analytic);
            // In these passes layout_info.xy carries the observer table and
            // the legacy RGB path flag. No observer data is uploaded otherwise.
            if caustic_glass & CausticMaterial::Abbe as u32 != 0 {
                uniforms.settings[4][0] = uniforms.raw.len() as u32;
                uniforms
                    .raw
                    .extend(caustic_observer::D65_RGB.map(|row| row.map(f32::to_bits)));
            }
            uniforms.settings[4][1] =
                caustic_glass & (CausticMaterial::Rgb as u32 | CausticMaterial::Clear as u32);
            let separate_point_guide = has_point
                && caustic_glass & CausticMaterial::Clear as u32 != 0
                && mesh_end > lights.keys.analytic;
            if separate_point_guide {
                uniforms.settings[4][1] |= SEPARATE_POINT_CAUSTIC_GUIDE;
            }
            let guide_bytes = if let Some(target) = photon_target(world, |material| {
                palette
                    .caustic_glass_rows
                    .get(material)
                    .is_some_and(|mode| *mode as u32 & caustic_glass != 0)
            }) {
                uniforms.settings[5][3] = uniforms.raw.len() as u32;
                uniforms.raw.push(target.map(f32::to_bits));
                8 * CAUSTIC_GUIDE_SIDE * CAUSTIC_GUIDE_SIDE * (1 + u32::from(separate_point_guide))
            } else {
                0
            };
            let bytes = size[0]
                .checked_mul(size[1])
                .and_then(|size| size.checked_mul(12))
                .and_then(|bytes| bytes.checked_add(guide_bytes))
                .ok_or_else(|| invalid("hybrid caustic buffer exceeds 32-bit addressing"))?;
            self.peak_scratch += u64::from(bytes);
            bytes as usize
        } else {
            0
        };
        let pooled = uniforms.secondary_sampled
            && lights.active > cfg.direct.candidates
            && (cfg.reflections.is_some() || cfg.indirect.levels != 0);
        let format = SurfaceLayout::select(
            world.instances().len(),
            hits.hybrid_palette()?.solid_rows.len(),
            palette.standard && palette.point_dielectric && palette.program.is_none(),
        );
        self.ensure(device, size, cfg, pooled, format)?;
        if let Some(gi) = &mut self.gi {
            if palette.program.is_some() {
                gi.history = None;
            } else if gi
                .history
                .as_ref()
                .is_none_or(|h| h.bytes != grid.extent[1])
            {
                gi.history = Some(ProbeHistory::allocate(device, grid.extent[1])?);
            }
            if let Some(h) = &gi.history {
                self.peak_scratch += u64::from(h.bytes);
            }
        }
        let refraction =
            cfg.indirect.levels > 0 && cfg.reflections.is_some_and(|r| r.transmission_layers > 0);
        let glass_psr = refraction && palette.has_clear_glass;
        if let Some(target) = optical_light_target {
            uniforms.settings[3][3] = uniforms.raw.len() as u32;
            uniforms.raw.push(target.map(f32::to_bits));
            uniforms.raw.push([mesh_end, 0, 0, 0]);
        }
        let nrd_guides = cfg.view == ViewMode::Beauty && specular == Denoiser::Nrd;
        let mirror_psr = nrd_guides && palette.may_have_delta_mirror && cfg.reflections.is_some();
        let rough_refraction = refraction
            && palette.has_closed_volumes
            && palette.has_glass
            && !palette.has_dispersion;
        let psr = nrd_guides && (glass_psr || mirror_psr || rough_refraction);
        if mirror_psr {
            uniforms.raw[22][3] |= 1 << 2;
            if input.lights.has_mapped_mesh_lights() {
                uniforms.raw[22][3] |= 1 << 3;
            }
        }
        if let Some(o) = &mut self.optics {
            if psr && o.psr.is_none() {
                o.psr = Some(texture(device, [size[0], 2 * size[1]])?);
            } else if !psr {
                o.psr = None;
            }
        }
        let mut prior_pose = None;
        if let Some(history) = input.previous.filter(|_| psr) {
            let inverse = super::super::visibility::ray_basis(history.vp);
            for (slot, row) in uniforms.raw[51..55]
                .iter_mut()
                .zip(inverse.transpose().to_cols_array_2d())
            {
                *slot = row.map(f32::to_bits);
            }
            if layout.software {
                uniforms.raw[55][0] = 2;
            } else if let World::Device(world) = input.world
                && let Some((_, snapshot)) = hits.prior_view()
            {
                uniforms.raw[55][0] = 1;
                if let Some(snapshot) = snapshot {
                    uniforms.raw[55] = [
                        if world.placements_held() { 3 } else { 2 },
                        uniforms.raw.len() as u32,
                        0,
                        0,
                    ];
                    world.pose_ranges(Some(snapshot), &[], |row| uniforms.raw.push(row))?;
                    prior_pose = Some(&snapshot.texture);
                }
            }
        }
        let track_shadows = psr;
        let casters = if track_shadows {
            self.casters.update(input.world, input.previous.is_some())?
        } else {
            None
        };
        let changed_shadows = casters.as_ref().is_some_and(|(_, b)| !b.is_empty());
        if let Some((_, boxes)) = &casters
            && changed_shadows
        {
            uniforms.raw[55][2] = uniforms.raw.len() as u32;
            uniforms.raw[55][3] = boxes.len() as u32;
            for bounds in boxes {
                uniforms.raw.extend([
                    bounds.low.extend(0.).to_array().map(f32::to_bits),
                    bounds.high.extend(0.).to_array().map(f32::to_bits),
                ]);
            }
        }
        let surfaces = self
            .surfaces
            .as_mut()
            .ok_or_else(|| invalid("missing surface storage"))?;
        let mut b = NativeShaderBatch::new(&device.context);
        let emitters = b.import_texture(&lights.data)?;
        let importance = b.import_texture(lights.light_table()?)?;
        let sky = if let Some(source) = sky_source {
            b.import_texture(source.distribution(false)?)?
        } else {
            emitters
        };
        let mut scene = world.bind(&mut b)?;
        palette.append(&mut b, &mut scene)?;
        let opacity = world.opacity();
        let mut frame = Frame {
            programs: &mut self.programs,
            size,
            layout,
            material: palette.program.as_ref().map(|p| p.source),
            features: LightingTypes {
                proposals: if pooled {
                    Proposals::Pool
                } else if uniforms.single_sky {
                    Proposals::ConstantSky
                } else {
                    Proposals::Direct
                },
                format,
                daylight: daylight.is_some(),
                scattering: !palette.no_scattering,
                enclosed: palette.has_closed_volumes,
                sheets: palette.has_thin_glass,
                dispersion: palette.has_dispersion,
                caustic,
                mirrors: palette.may_have_mirror,
                optical_light_density: optical_light_target.is_some(),
                // Reuse the palette and geometry proofs from the shared transport
                // code. This keeps unused material and vertex paths out of the
                // large probe and optical shaders [H61].
                surface: if palette.core_repeat && palette.program.is_none() {
                    Surface::CoreRepeat
                } else {
                    Surface::General
                },
                cutouts: if !layout.software && opacity.block_cutouts && opacity.has_uv_table() {
                    Cutouts::IndexedBlock
                } else {
                    Cutouts::General
                },
                basic_vertices: matches!(input.world, World::Device(geometry)
                    if geometry.stream_slots == 0
                        && geometry.vertex_fetch != super::super::VertexFetch::General),
                ray_generation: !layout.software
                    && device.context.adapter.supports_local_ray_generation(size),
            },
            separate_optical_media: glass_psr || mirror_psr,
            config: b.buffer(bytemuck::bytes_of(&uniforms.settings).to_vec())?,
            constants: uniforms.settings,
            table: b.buffer(bytemuck::cast_slice(&uniforms.raw).to_vec())?,
            lights: [emitters, importance, sky],
            ambient_sky: daylight.map(|(tex, _)| b.import_texture(tex)).transpose()?,
            world: scene,
            pool: None,
            grid: None,
            optical_light_grid: None,
        };
        let bindings = self.filters.begin(&mut b, input)?;
        if let Some(table) = &self.pool {
            frame.pool =
                Some(frame.run(&mut b, Pass::Samples, &[importance, sky, emitters], table)?);
        }
        let receivers = b.import_texture(hits.hits())?;
        let reuse = input.previous.is_some() && cfg.direct.history > 0 && sampled;
        let mut begin = vec![receivers];
        let old = if input.previous.is_some() {
            Some(b.import_texture(&surfaces.g[0])?)
        } else {
            None
        };
        if reuse {
            begin.push(old.ok_or_else(|| invalid("missing surface history"))?);
            begin.push(b.import_texture(&surfaces.reservoirs[0])?);
        }
        let reservoir = b.overwrite_texture(&surfaces.reservoirs[1])?;
        begin.push(reservoir);
        let g = frame.run(&mut b, Pass::GBuffer(reuse), &begin, &surfaces.g[1])?;
        let sun = b.overwrite_texture(&self.sun)?;
        let highlights = b.overwrite_texture(&self.highlights)?;
        let direct = frame.run(
            &mut b,
            Pass::Direct(cfg.direct.neighbors != 0 && sampled),
            &[receivers, g, reservoir, highlights, sun],
            &self.di,
        )?;
        let mut shadow_args = vec![receivers, g, sun];
        if shadows == Denoiser::Nrd {
            shadow_args.push(frame.signal(
                &mut b,
                Pass::ShadowSignal,
                &[receivers, g, sun],
                &self.filters,
                bindings.as_ref(),
                Signal::Penumbra,
                None,
            )?);
        }
        let visibility = frame.run(
            &mut b,
            Pass::Ambient(shadows == Denoiser::Nrd, cfg.occlusion.radius > 0.),
            &shadow_args,
            &self.visibility,
        )?;
        let mut lighting = vec![receivers, g, sun, visibility, direct, highlights];
        if diffuse == Denoiser::Nrd {
            lighting.push(frame.signal(
                &mut b,
                Pass::DiffuseSignal,
                &[receivers, g, direct],
                &self.filters,
                bindings.as_ref(),
                cfg.diffuse_filter.signal(),
                None,
            )?);
        }
        if let Some(gi) = &self.gi {
            lighting.push(frame.integrate(
                &mut b,
                [receivers, g],
                grid,
                gi,
                input.stable_probes,
            )?);
        }
        let photon_grid = caustic
            .then(|| frame.trace_caustics(&mut b, [receivers, g], caustic_bytes))
            .transpose()?;
        lighting.extend(photon_grid);
        let base = frame.run(
            &mut b,
            Pass::Base {
                diffuse: diffuse == Denoiser::Nrd,
                indirect: self.gi.is_some(),
                caustic,
            },
            &lighting,
            &self.base,
        )?;
        if optical_light_target.is_some() {
            let header = OPTICAL_LIGHT_BUCKETS * OPTICAL_LIGHT_SLOTS;
            let [width, height] = OPTICAL_LIGHT_EXTENT;
            let bytes = 4 * header + 48 * width * height;
            let light_grid = scratch(&mut b, bytes as usize)?;
            self.peak_scratch += u64::from(bytes);
            frame.dispatch(
                &mut b,
                Pass::OpticalLightClear,
                [width, header / width],
                &[light_grid],
                None,
                None,
            )?;
            frame.dispatch(
                &mut b,
                Pass::OpticalLightTrace,
                OPTICAL_LIGHT_EXTENT,
                &[light_grid],
                None,
                None,
            )?;
            frame.optical_light_grid = Some(light_grid);
        }
        let optics = self.optics.as_ref().zip(cfg.reflections);
        let (color, optical_guides) = if let Some((o, options)) = optics {
            let screen = options.screen_steps > 0;
            let split = !layout.software && palette.has_glass;
            let reflect = if split {
                OpticalPass::Reflect
            } else {
                OpticalPass::Unified
            };
            let optical_input = [receivers, g, base];
            let mut optics_args = optical_input.to_vec();
            let psr_out = o.psr.as_ref().map(|t| b.overwrite_texture(t)).transpose()?;
            let previous = prior_pose.map(|t| b.import_texture(t)).transpose()?;
            let psr_inputs = psr_out.map(|out| [out, previous.unwrap_or(base)]);
            let (reflected, transmitted, target) = if split {
                let mut mirror_args = optical_input.to_vec();
                if mirror_psr {
                    mirror_args.extend(psr_inputs.into_iter().flatten());
                }
                let reflected = frame.run(
                    &mut b,
                    Pass::Optics(screen, reflect, mirror_psr, false),
                    &mirror_args,
                    &o.reflected,
                )?;
                (Some(reflected), None, &o.transmitted)
            } else {
                let transmitted = b.overwrite_texture(&o.transmitted)?;
                optics_args.push(transmitted);
                (None, Some(transmitted), &o.reflected)
            };
            optics_args.extend(psr_inputs.into_iter().flatten());
            // PSR requires NRD, so its optical pass can reuse the unused spatial resolve texture.
            let coverage = if psr_out.is_some()
                && glass_psr
                && cfg.temporal()
                && input.output_size == size
                && !palette.has_dispersion
                && OpticalGuides::supports_coverage(cfg.anti_aliasing)
            {
                let receivers = b.overwrite_texture(&o.resolved)?;
                optics_args.push(receivers);
                Some(receivers)
            } else {
                None
            };
            let traced = frame.run(
                &mut b,
                Pass::Optics(
                    screen,
                    if split {
                        OpticalPass::Continue
                    } else {
                        reflect
                    },
                    psr,
                    coverage.is_some(),
                ),
                &optics_args,
                target,
            )?;
            let reflected = reflected.unwrap_or(traced);
            let transmitted = transmitted.unwrap_or(traced);
            let nrd = specular == Denoiser::Nrd;
            let confidence = if changed_shadows && super::denoise::supports_confidence() {
                if self.confidence.as_ref().is_none_or(|t| t.size != size) {
                    self.confidence = Some(device.context.create_texture_format(
                        size,
                        1,
                        false,
                        crate::ShaderTextureFormat::R32Float,
                    )?);
                }
                Some(b.overwrite_texture(self.confidence.as_ref().unwrap())?)
            } else {
                None
            };
            let clean = if nrd {
                let mut signal = vec![receivers, g, reflected, transmitted];
                signal.extend(psr_out);
                frame.signal(
                    &mut b,
                    Pass::Resolve(true, psr, changed_shadows, confidence.is_some()),
                    &signal,
                    &self.filters,
                    bindings.as_ref(),
                    Signal::Specular,
                    confidence,
                )?
            } else {
                frame.run(
                    &mut b,
                    Pass::Resolve(false, false, false, false),
                    &[receivers, g, reflected],
                    &o.resolved,
                )?
            };
            let mut composition = vec![receivers, g, base, reflected, transmitted, clean];
            composition.extend(psr_out);
            let reflected_caustic =
                photon_grid.filter(|_| caustic_glass & CausticMaterial::Clear as u32 != 0);
            composition.extend(reflected_caustic);
            let color = frame.run(
                &mut b,
                Pass::Compose(nrd, psr, reflected_caustic.is_some()),
                &composition,
                &o.color,
            )?;
            (
                color,
                psr_out.map(|psr| OpticalGuides {
                    psr,
                    coverage,
                    mirror_history: mirror_psr,
                }),
            )
        } else {
            (base, None)
        };
        self.aa.record(
            device,
            &mut b,
            &mut frame,
            input,
            [receivers, g, color, old.unwrap_or(g)],
            optical_guides,
        )?;
        let job = b.submit()?;
        jobs.push(job.measured("Hybrid lighting", start, 0));
        if let Some(h) = self.gi.as_mut().and_then(|gi| gi.history.as_mut()) {
            h.next = 1 - h.next;
            h.valid = true;
        }
        if let Some((next, _)) = casters {
            self.casters = next;
        } else if !track_shadows {
            self.casters = super::shadow_motion::Casters::default();
            self.confidence = None;
        }
        surfaces.advance();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{SurfaceLayout, fits_compact};

    #[test]
    fn hybrid_surface_layout_never_truncates_or_aliases_planes() {
        use SurfaceLayout::*;
        assert_eq!(SurfaceLayout::select(16384, 1024, true), Constant);
        assert_eq!(SurfaceLayout::select(16384, 1024, false), Tagged);
        assert_eq!(SurfaceLayout::select(16385, 32, true), Full);
        assert_eq!(SurfaceLayout::select(41, 1025, false), Full);
        for h in 1..=17 {
            let [width, height] = Tagged.extent([7, h]);
            assert_eq!(width, 21);
            assert!(height <= 2 * h);
            let mut occupied = std::collections::HashSet::new();
            for plane in 0u32..5 {
                for y in 0..h {
                    let row = y + plane.saturating_sub(3) * h;
                    let (tile, line) = if plane < 3 {
                        (plane, y)
                    } else {
                        (row % 3, h + row / 3)
                    };
                    assert!((tile + 1) * 7 <= width && line < height);
                    assert!(occupied.insert((tile, line)));
                }
            }
        }
    }

    #[test]
    fn hybrid_surface_tag_requires_lossless_ids() {
        assert!(fits_compact(16384, 1024));
        assert!(!fits_compact(16385, 1));
        assert!(!fits_compact(1, 1025));
        assert!(!fits_compact(1, 0));
    }
}
