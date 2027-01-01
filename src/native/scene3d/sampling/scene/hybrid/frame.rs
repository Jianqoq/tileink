//! All frame attachments are resident. The temporal pair rotates only after
//! the entire frame has been recorded. Never alias a pass input with its output.
use super::super::{
    GpuLights, GpuVisibility, Layout, Light, LightKind, Result, SamplingDevice, invalid,
};
use super::program::{
    Cutouts, FrontProbes, LightingTypes, LocalLighting, OpticalPass, POOL_SIDE, Proposals, Surface,
    SurfaceLayout,
};
use super::{
    Denoiser,
    graph::{HybridGraph, Modules, Stage},
};
use super::{
    Mat4, Previous, PrimaryCamera, Settings, View,
    program::{Pass, Programs},
    reconstruction::{Reconstruction, Source as ReconstructionSource},
};
use crate::native::runtime::reconstruction::nrd_sdk::Signal;
use crate::scene3d::sampling::{Domain, Sequence, Sequences, resident::texture};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeSubmission, NativeTexture};
use std::time::Instant;

pub(super) struct Input<'a> {
    pub world: super::World<'a>,
    pub basic_vertices: bool,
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

impl SurfaceLayout {
    pub(super) const fn select(slots: usize, rows: usize, constant_lobes: bool) -> Self {
        if !fits_compact(slots, rows) {
            Self::Full
        } else if constant_lobes {
            Self::Constant
        } else {
            Self::Tagged
        }
    }

    const fn extent(self, [w, h]: [u32; 2]) -> [u32; 2] {
        // The first three planes are side by side. hy_tile interleaves
        // remaining rows into the same width, including odd extents.
        let tail = match self {
            Self::Full => h,
            Self::Tagged => (2 * h).div_ceil(3),
            Self::Constant => 0,
        };
        [3 * w, h + tail]
    }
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
    local_emitters: super::emitters::LocalEmitters,
    strata: Option<NativeTexture>,
    storage: SurfaceLayout,
    samples: Option<NativeTexture>,
    current: Images,
    previous: Images,
    direct: NativeTexture,
    ambient: NativeTexture,
    probes: Option<super::probes::Probes>,
    restir_gi: Option<super::restir_gi::History>,
    orca_sharc: Option<super::orca_sharc::Cache>,
    nrc: Option<super::nrc::Cache>,
    queue: Option<super::probes::Work>,
    base: NativeTexture,
    optics: Option<[NativeTexture; 2]>,
    transmission: Option<NativeTexture>,
    rays: Option<NativeTexture>,
    graph: HybridGraph,
    color: NativeTexture,
    aa: Reconstruction,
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
    samples: Option<Res>,
    strata: Option<Res>,
    front_queue: Option<Res>,
}

impl Frame<'_> {
    fn trace_front_hits(
        &mut self,
        b: &mut NativeShaderBatch,
        receivers: Res,
        g: Res,
    ) -> Result<()> {
        let queue = self
            .front_queue
            .ok_or_else(|| invalid("missing front probe queue"))?;
        let mut args = vec![self.config, self.raw, receivers, g, queue];
        args.extend_from_slice(&self.geometry);
        b.profile_group("Hybrid indirect / Probe first hits");
        b.record(
            self.programs
                .get(Pass::ProbeFirst, self.size, self.scene, self.point)?,
            &args,
        )?;
        Ok(())
    }

    pub(super) fn multi(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
    ) -> Result<()> {
        self.multi_filtered(b, pass, inputs, None)
    }
    fn multi_filtered(
        &mut self,
        b: &mut NativeShaderBatch,
        pass: Pass,
        inputs: &[Res],
        filter: Option<Res>,
    ) -> Result<()> {
        let types = self.programs.types.for_pass(pass);
        if inputs.len() != pass.resource_names(types).len() + pass.transmission_inputs(types).len()
        {
            return Err(invalid("hybrid guide list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        args.extend(filter);
        let mut extent = self.size;
        if self.programs.types.for_pass(pass).nrc_checkerboard {
            extent[0] = extent[0].div_ceil(2);
        }
        b.record(self.programs.get(pass, extent, self.scene, None)?, &args)?;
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
        let camera = self.programs.types.enclosed && matches!(pass, Pass::GBuffer(_));
        let types = self.programs.types.for_pass(pass);
        let (inputs, deferred_transmission) = if self.programs.types.separate_transmission
            && matches!(pass, Pass::Optics(_, OpticalPass::Reflect))
        {
            let (&transmission, inputs) = inputs
                .split_last()
                .ok_or_else(|| invalid("missing optical transmission output"))?;
            (inputs, Some(transmission))
        } else {
            (inputs, None)
        };
        if inputs.len()
            != pass.resource_names(types).len()
                + usize::from(camera)
                + pass.transmission_inputs(types).len()
        {
            return Err(invalid("hybrid resource list mismatch"));
        }
        let mut args = vec![self.config, self.raw];
        args.extend_from_slice(inputs);
        if matches!(pass, Pass::Direct(_)) {
            args.extend(self.strata);
        }
        if self.programs.types.for_pass(pass).front_probes.grouped() {
            args.push(
                self.front_queue
                    .ok_or_else(|| invalid("missing front probe queue"))?,
            );
        }
        args.extend(filtered);
        if pass.lighting() {
            args.extend(self.lighting);
        }
        if self.programs.types.for_pass(pass).proposals == Proposals::Pool {
            args.push(
                self.samples
                    .ok_or_else(|| invalid("missing hybrid light samples"))?,
            );
        }
        if pass.geometry() {
            args.extend_from_slice(&self.geometry);
        }
        let out = b.overwrite_texture(output)?;
        args.push(out);
        let extent = if types.nrc_checkerboard {
            [self.size[0].div_ceil(2), self.size[1]]
        } else if pass == Pass::LocalSamples {
            super::emitters::STRATA_SIZE
        } else if matches!(
            pass,
            Pass::Temporal | Pass::Reconstructed | Pass::OrcaSharc(true)
        ) {
            output.size
        } else {
            self.size
        };
        // Inlining both sides can exhaust DXC's stack on software
        // queries or opacity-mapped geometry (D94, D108).
        // Process the existing front first, sharing
        // the output and all scene bindings with the rear receiver pass.
        if pass.split_probes(self.scene) {
            b.profile_group("Hybrid indirect / Front probes");
            let front = Pass::Probe(false);
            let mut ordinary = args.clone();
            ordinary.drain(2 + front.inputs().len()..2 + inputs.len());
            if self.programs.types.front_probes.grouped() {
                ordinary.insert(
                    2 + front.inputs().len(),
                    self.front_queue
                        .ok_or_else(|| invalid("missing front probe queue"))?,
                );
            }
            b.record(
                self.programs.get(front, extent, self.scene, self.point)?,
                &ordinary,
            )?;
            args.splice(2..2 + inputs.len(), pass.rear_inputs(inputs, self.scene));
            b.profile_group("Hybrid indirect / Rear receivers");
        }
        b.record(
            self.programs.get(pass, extent, self.scene, self.point)?,
            &args,
        )?;
        // The first pass is the sole producer of the continuation queue.
        if let Pass::Optics(filter, OpticalPass::Reflect) = pass {
            // The reflection-only pass cannot write transmission. Bind it
            // only to the continuation that owns the glass paths.
            if let Some(transmission) = deferred_transmission {
                args.insert(2 + inputs.len(), transmission);
            }
            b.profile_group("Hybrid optics / Continuation");
            b.record(
                self.programs.get(
                    Pass::Optics(filter, OpticalPass::Continue),
                    extent,
                    self.scene,
                    self.point,
                )?,
                &args,
            )?;
        }
        Ok(out)
    }
}

enum RearGuides<'a> {
    Off,
    Cascades {
        lights: &'a super::super::light::LightSet,
        separate_glass: bool,
    },
    Transmission,
}

impl Input<'_> {
    fn reservoir_history(&self) -> bool {
        self.previous.is_some_and(|previous| {
            // Rigid streaming remaps surface motion, but proposals can
            // still refer to emitter rows from the old acceleration table.
            !matches!(self.world, super::World::Device(scene) if scene.streamed_rows.is_some()
                && !previous.scene.ptr_eq(&std::rc::Rc::downgrade(&scene.identity)))
        })
    }

    fn uniforms(
        &self,
        hits: &GpuVisibility,
        active: [Denoiser; 3],
        reuse_slots: u32,
        split_optics: bool,
        rear: RearGuides<'_>,
        local_emitters: (&[[u32; 4]], u32),
    ) -> Result<Vec<u8>> {
        let mut raw = vec![[0u32; 4]; super::filters::TABLE_START];
        raw[super::filters::FILTER_START..].copy_from_slice(&self.settings.filters.rows());
        let sheet_guides = !matches!(rear, RearGuides::Off);
        raw[super::filters::TABLE_START - 1][3] = u32::from(sheet_guides);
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
            u32::from(self.previous.is_some()) | (u32::from(self.reservoir_history()) << 1),
            d.spatial_radius.to_bits(),
            s.view as u32,
            if s.pixel_gi() { 1 } else { s.indirect.levels },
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
        // NRC supplies its own indirect visibility. Beauty never consumes
        // the scalar AO channel, which remains available in the AO view.
        let ao_radius = if s.nrc.is_some() && s.view == super::ViewMode::Beauty {
            0.
        } else {
            s.occlusion.radius
        };
        raw[5] = [
            ao_radius,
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
        // One primary event plus up to three steps per layer (D90).
        // A reference depth limit can shorten this, never extend it.
        let events = r
            .max_optical_bounces
            .map_or(0, |n| n.get().min(u16::MAX.into()));
        raw[20] = [
            r.screen_steps | (events << 16),
            r.max_roughness.to_bits(),
            r.min_rate.to_bits(),
            r.transmission_layers,
        ];
        raw[21] = [
            s.indirect.spacing.to_bits(),
            s.indirect.directions,
            s.indirect.capacity,
            // 0 off, 1 unified, 2 front and back of the optical queue.
            u32::from(s.reflections.is_some()) + u32::from(split_optics),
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
            active[1] as u32,
            u32::from(s.view == super::ViewMode::Beauty)
                | (u32::from(matches!(rear, RearGuides::Transmission)) << 1)
                | (u32::from(matches!(
                    rear,
                    RearGuides::Cascades {
                        separate_glass: true,
                        ..
                    }
                )) << 2),
            active[2] as u32,
        ];
        // Screen-space colors are valid only if camera and continuation
        // rays see the same set of instances.
        raw[24][1..3].copy_from_slice(&self.output_size);
        raw[24][3] = reuse_slots;
        raw[33][1] = s.glass_diffuse_reduction.unwrap_or_default().to_bits();
        raw[24][0] = u32::from(
            self.world
                .bound()
                .opacity()
                .transport_masks
                .iter()
                .all(|m| {
                    (m & super::super::CAMERA_MASK != 0) == (m & super::super::SECONDARY_MASK != 0)
                }),
        );
        // Row 33 keeps the point table count / flag in x / w.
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
        let (local_emitters, primary_emitters) = local_emitters;
        if !local_emitters.is_empty() {
            // Append after the variable length material table. The camera
            // uses xyz only. Keep this offset out of the material address space.
            raw[2][3] = raw.len() as u32;
            // A reconstruction can combine complementary subpixel phases.
            // Keep raw, unaccumulated output free of intentional flicker.
            let rotation = if s.temporal() { self.index & 7 } else { 0 };
            raw.push([
                primary_emitters,
                rotation,
                (local_emitters.len() / 2) as u32,
                0,
            ]);
            raw.extend_from_slice(local_emitters);
        }
        // D108. Surface replacement and point programs are exclusive.
        // Reuse a point-parameter row to index registered triangle emitters
        // for reflected next-event estimation and the complementary BSDF hit.
        if let RearGuides::Cascades { lights: set, .. } = rear
            && hits.palette()?.may_have_mirror
            && let Some((_, last)) = set.keys.meshes.last()
        {
            raw[25] = [
                raw.len() as u32,
                set.mesh_pages,
                set.keys.analytic,
                last.end,
            ];
            // Each registered instance contributes every indexed triangle.
            // Only the page membership masks are needed at a BSDF hit.
            raw.extend_from_slice(&set.mesh_ranges[..set.mesh_pages as usize]);
        }
        // Row 40.w is zero when disabled, one for static or software
        // geometry, or the absolute pose-range table offset (M1, D81).
        if sheet_guides
            && self.previous.is_some()
            && let super::World::Device(scene) = self.world
            && let Some((_, Some(snapshot))) = hits.prior_view()
        {
            raw[super::filters::TABLE_START - 1][3] = raw.len() as u32;
            scene.pose_ranges(Some(snapshot), &[], |row| raw.push(row))?;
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
            local_emitters: super::emitters::LocalEmitters::default(),
            strata: None,
            storage: SurfaceLayout::Constant,
            samples: None,
            current: Images::new(device, size)?,
            previous: Images::new(device, size)?,
            direct: texture(device, [w, h * 2])?,
            ambient: texture(device, size)?,
            probes: None,
            restir_gi: None,
            orca_sharc: None,
            nrc: None,
            queue: None,
            base: texture(device, size)?,
            optics: None,
            transmission: None,
            rays: None,
            graph: HybridGraph::default(),
            color: texture(device, size)?,
            aa: Reconstruction::default(),
            filters: super::denoise::Filters::default(),
            active: [Denoiser::Off; 3],
        })
    }
    pub fn configure_surfaces(
        &mut self,
        device: &SamplingDevice,
        size: [u32; 2],
        storage: SurfaceLayout,
    ) -> Result<bool> {
        let size = storage.extent(size);
        if self.current.g.size == size {
            // Even a 1- or 2-row image can change encodings without resizing.
            return Ok(std::mem::replace(&mut self.storage, storage) != storage);
        }
        // Allocate the entire new pair before invalidating the old history.
        let current = texture(device, size)?;
        let previous = texture(device, size)?;
        self.storage = storage;
        self.current.g = current;
        self.previous.g = previous;
        Ok(true)
    }
    pub fn prepare_nrc(
        &mut self,
        device: &SamplingDevice,
        world: super::World<'_>,
        size: [u32; 2],
        requested: bool,
        generation: u64,
        streaming_bounds: Option<[[f32; 3]; 2]>,
    ) -> Result<bool> {
        if requested {
            self.nrc.get_or_insert_with(Default::default).prepare(
                device,
                world,
                size,
                generation,
                streaming_bounds,
            )
        } else {
            self.nrc = None;
            Ok(false)
        }
    }
    pub fn bytes(&self) -> u64 {
        let bytes = |t: &NativeTexture| u64::from(t.size[0]) * u64::from(t.size[1]) * 16;
        2 * (bytes(&self.current.g) + bytes(&self.current.reservoirs))
            + bytes(&self.direct)
            + bytes(&self.ambient)
            + self.samples.as_ref().map_or(0, bytes)
            + self.strata.as_ref().map_or(0, bytes)
            + self.queue.as_ref().map_or(0, super::probes::Work::bytes)
            + self.probes.as_ref().map_or(0, super::probes::Probes::bytes)
            + self
                .restir_gi
                .as_ref()
                .map_or(0, super::restir_gi::History::bytes)
            + self
                .orca_sharc
                .as_ref()
                .map_or(0, super::orca_sharc::Cache::bytes)
            + self.nrc.as_ref().map_or(0, super::nrc::Cache::bytes)
            + bytes(&self.base)
            + self.rays.as_ref().map_or(0, bytes)
            + self
                .optics
                .as_ref()
                .map_or(0, |pair| bytes(&pair[0]) + bytes(&pair[1]))
            + self.transmission.as_ref().map_or(0, bytes)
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
    pub fn adaptive_screen_probes(&self) -> bool {
        self.programs.types.adaptive_screen_probes
    }

    pub const fn nrc_checkerboard(&self) -> bool {
        self.filters.checkerboard()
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
        let scene = input.world.bound();
        let set = lights.resolve_material(
            scene,
            Some(palette),
            super::super::mesh_light::LightPreparation::Hybrid,
        )?;
        let mut layout = scene.descriptors();
        layout.pages = palette.pages_count();
        let settings = input.settings;
        let opacity = scene.opacity();
        // Pair selection is receiver dependent. Share global draws only
        // when they amortize a screen of nontrivial panorama inversions.
        let samples = !layout.software
            && set.active >= 3
            && size[0].saturating_mul(size[1]) >= POOL_SIDE * POOL_SIDE
            && lights.extra.environment.as_ref().is_some_and(|s| {
                let [w, h, ..] = s.extent;
                (w > 1 || h > 1) && w <= 16384 && h <= 16384
            });
        self.programs.types = LightingTypes {
            pixel_gi: settings.pixel_gi(),
            nrc_signal: settings.nrc.is_some(),
            nrc_checkerboard: false,
            separate_transmission: false,
            gi_continuation_roulette: settings
                .restir_gi
                .is_some_and(|gi| gi.continuation_roulette && gi.bounces > 1),
            local_lighting: LocalLighting::Off,
            direct_specular_plane: 0,
            adaptive_screen_probes: false,
            adaptive_glass: false,
            front_probes: FrontProbes::Ungrouped,
            proposals: if samples {
                Proposals::Pool
            } else if lights
                .extra
                .environment
                .as_ref()
                .is_some_and(|s| s.extent == [1, 1, 0, 0])
            {
                Proposals::ConstantSky
            } else {
                Proposals::Direct
            },
            storage: self.storage,
            basic_vertices: input.basic_vertices,
            // ReSTIR GI's candidate RayGen improved Vulkan in paired Bistro
            // replays. DX12's candidate compute pass was faster in isolation.
            indirect_ray_generation: device.context.backend() == crate::NativeBackend::Vulkan,
            ray_generation: !layout.software
                && device
                    .context
                    .adapter
                    .supports_local_ray_generation(size.map(|n| n.div_ceil(8) * 8)),
            surface: if palette.core_repeat
                && palette.simple_lobes
                && palette.no_scattering
                && !palette.point_color
            {
                Surface::CoreRepeat
            } else if !palette.standard || !palette.point_color {
                Surface::General
            } else if palette.point_dielectric {
                Surface::PointDielectric
            } else {
                Surface::PointColor
            },
            cutouts: match (
                layout.software,
                opacity.point_cutouts(),
                opacity.block_cutouts,
                opacity.has_uv_table(),
            ) {
                (true, ..) => Cutouts::General,
                (_, true, _, true) => Cutouts::IndexedPoint,
                (_, true, _, false) => Cutouts::Point,
                (_, _, true, true) => Cutouts::IndexedBlock,
                (_, _, true, false) => Cutouts::Block,
                _ => Cutouts::General,
            },
            directional: lights.directional_analytics(),
            scattering: !palette.no_scattering,
            dispersive: palette.has_dispersion,
            enclosed: palette.has_closed_volumes
                && settings
                    .reflections
                    .is_some_and(|r| r.transmission_layers > 0),
        };
        let mut cfg = lights.lighting_params(size);
        cfg[0][2] = set.active;
        cfg[0][3] = input.index;
        // Small delta sets can have exact visibility within the candidate
        // budget (D84). Reserve at least one proposal for the residual
        // distribution. Precomputed panorama pools use a different PDF.
        let fixtures = set.keys.analytic;
        let exact = if !samples
            && fixtures > 0
            && fixtures + u32::from(fixtures < set.active) <= settings.direct.candidates
            && lights
                .source
                .iter()
                .filter(|l| l.emission != [0.; 3])
                .all(|light| {
                    light.radius == 0. && !matches!(light.kind, LightKind::Rectangle { .. })
                }) {
            fixtures
        } else {
            0
        };
        cfg[1] = [
            settings.seed,
            5,
            Sequences::uniform(Sequence::Pcg).packed(),
            exact,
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
            set.keys.analytic,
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
        self.programs.types.nrc_checkerboard = self.filters.checkerboard();
        let (local_emitters, primary_emitters) = if self.active[1] == Denoiser::Nrd
            && self.active[2] == Denoiser::Nrd
            && settings.view == super::ViewMode::Beauty
            && (settings.indirect.levels > 0 || settings.pixel_gi())
            && settings.reflections.is_some()
            && palette.program.is_none()
            && (input.key.is_none()
                || size[1] <= device.context.capabilities().max_texture_dimension / 4)
        {
            self.local_emitters.prepare(scene, lights, &set)
        } else {
            (&[][..], 0)
        };
        self.programs.types.local_lighting = if local_emitters.is_empty() {
            LocalLighting::Off
        } else {
            LocalLighting::CompactEmitters
        };
        // Without a directional source its plane is free for local lighting.
        let mut planes = if !local_emitters.is_empty() && input.key.is_some() {
            4
        } else if self.active[2] == Denoiser::Off {
            2
        } else {
            3
        };
        if self.active[1] == Denoiser::Nrd
            && settings.view == super::ViewMode::Beauty
            && settings.reflections.is_some_and(|r| r.max_roughness < 1.)
            && set.active != 0
            && !single_delta
            && size[1] <= device.context.capabilities().max_texture_dimension / (planes + 1)
        {
            self.programs.types.direct_specular_plane = planes as u8;
            planes += 1;
        }
        let extent = [size[0], size[1] * planes];
        if self.direct.size != extent {
            self.direct = texture(device, extent)?;
        }
        let transmission = settings
            .reflections
            .is_some_and(|r| r.transmission_layers > 0);
        let replace_transmission = settings.pixel_gi()
            && transmission
            && palette.has_glass
            && self.active[2] == Denoiser::Nrd;
        let reuse = self.active[1] == Denoiser::Nrd
            && settings.view == super::ViewMode::Beauty
            && (settings.indirect.levels > 0 || settings.nrc.is_some() || replace_transmission)
            && settings.reflections.is_some();
        let modules = Modules {
            proposals: samples || !local_emitters.is_empty(),
            reconstruction: settings.temporal()
                && settings.anti_aliasing != super::AntiAliasing::Off,
            indirect: settings.indirect.levels > 0 || settings.pixel_gi(),
            restir_gi: settings.restir_gi.is_some(),
            orca_sharc: settings.orca_sharc.is_some(),
            nrc: settings.nrc.is_some(),
            optics: settings.reflections.is_some(),
            shadow: self.active[0] == Denoiser::Nrd,
            diffuse: self.active[2] == Denoiser::Nrd,
            specular: self.active[1] == Denoiser::Nrd,
        };
        self.programs.types.adaptive_screen_probes = settings.adaptive_screen_probes
            && modules.indirect
            && !modules.pixel_gi()
            && modules.diffuse
            && settings.view == super::ViewMode::Beauty;
        let plan = self.graph.plan(modules)?;
        if !modules.optics {
            self.optics = None;
        }
        if !modules.indirect || modules.pixel_gi() {
            self.probes = None;
        }
        if !modules.restir_gi {
            self.restir_gi = None;
        }
        if !modules.orca_sharc {
            self.orca_sharc = None;
        }
        if !samples {
            self.samples = None;
        }
        if local_emitters.is_empty() {
            self.strata = None;
        }
        if !modules.reconstruction {
            self.aa = Reconstruction::default();
        }
        let fuse_guides = modules.reconstruction
            && settings.view == super::ViewMode::Beauty
            && palette.program.is_none();
        if fuse_guides {
            self.aa.prepare(device, size, input)?;
        }
        // The two producers and the optical dispatch must agree on which
        // end owns glass. Only split if the media walker will actually run.
        // The continuation queue has a single slot per lobe. Complete
        // the correlated bands on one invocation in dispersive materials.
        let split_optics = !palette.has_dispersion
            && !layout.software
            && palette.has_glass
            && !palette.point_color
            && palette.program.is_none()
            && settings
                .reflections
                .is_some_and(|r| r.transmission_layers > 0);
        let rear_guides = reuse
            && self.active[2] == Denoiser::Nrd
            && (layout.software || input.previous.is_none() || hits.prior_view().is_some());
        let cascade_transmission =
            rear_guides && !settings.pixel_gi() && transmission && palette.has_glass;
        let sheet_guides = cascade_transmission
            || rear_guides
                && !settings.pixel_gi()
                && palette.program.is_none()
                && (palette.may_have_mirror || (transmission && palette.has_closed_volumes));
        // The pane's diffuse slot is free for the rear receiver. Keep its
        // reflection on the foreground specular guides (D1, D81).
        let guided_transmission = rear_guides && replace_transmission;
        self.programs.types.adaptive_glass =
            guided_transmission && settings.glass_diffuse_reduction.is_some();
        self.programs.types.separate_transmission = guided_transmission || cascade_transmission;
        if (guided_transmission || cascade_transmission) && !modules.nrc {
            if self.transmission.is_none() {
                self.transmission = Some(texture(device, size)?);
            }
        } else {
            self.transmission = None;
        }
        // Group work only when the front already has its own RayGen.
        let group_front = self.programs.types.ray_generation
            && sheet_guides
            && Pass::Probe(true).split_probes(layout);
        let work = if plan.secondary {
            if self.rays.is_none() {
                self.rays = Some(texture(device, size)?);
            }
            Some(super::probes::Work::acquire(
                &mut self.queue,
                device,
                size,
                reuse,
                group_front,
            )?)
        } else {
            self.rays = None;
            self.queue = None;
            None
        };
        self.programs.types.front_probes =
            work.map_or(FrontProbes::Ungrouped, super::probes::Work::front_probes);
        let raw = b.buffer(input.uniforms(
            hits,
            self.active,
            work.map_or(0, |work| work.slots),
            split_optics,
            if guided_transmission || (cascade_transmission && palette.program.is_some()) {
                // Point programs own the parameter row used by cascade mirror
                // replacement. Preserve their data and replace glass only.
                RearGuides::Transmission
            } else if sheet_guides {
                RearGuides::Cascades {
                    lights: &set,
                    separate_glass: cascade_transmission,
                }
            } else {
                RearGuides::Off
            },
            (local_emitters, primary_emitters),
        )?)?;
        let mut geometry = scene.bind(&mut b)?;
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
            samples: None,
            strata: None,
            front_queue: None,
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
        let signal = |i: usize| {
            guides
                .as_ref()
                .filter(|_| self.active[i] == Denoiser::Nrd)
                .map(|t| t.input)
        };
        let ready =
            |res: Option<Res>| res.ok_or_else(|| invalid("unproduced hybrid graph resource"));
        let mut g = None;
        let mut initial = None;
        let mut direct = None;
        let mut shadow = None;
        let mut ambient = None;
        let mut grid = None;
        let mut bounce_ray = None;
        let mut nrc_distance = None;
        let mut pixel_gi_output = None;
        let mut transmission = None;
        let mut diffuse = None;
        let mut base = None;
        let mut optical = None;
        let mut resolved = None;
        let mut specular = None;
        let mut hdr = None;
        let mut packed_guides = None;
        let mut queue = None;
        let mut reflect = None;
        let gi_source = modules
            .pixel_gi()
            .then(|| super::restir_gi::Source::new(input.world, input.key));
        let cache_eye = modules.orca_sharc.then(|| {
            input
                .view
                .camera
                .inverse()
                .w_axis
                .truncate()
                .extend(1.)
                .to_array()
        });
        for &stage in plan.passes() {
            b.profile_group(stage.profile_name());
            match stage {
                Stage::LightProposals => {
                    if !local_emitters.is_empty() {
                        let [width, height] = super::emitters::STRATA_SIZE;
                        if self.strata.is_none() {
                            self.strata = Some(texture(device, [width * 3, height])?);
                        }
                        let table = self
                            .strata
                            .as_ref()
                            .ok_or_else(|| invalid("missing local light samples"))?;
                        frame.strata = Some(frame.run(&mut b, Pass::LocalSamples, &[], table)?);
                    }
                    if samples {
                        if self.samples.is_none() {
                            // Canonical samples, two sky planes and a resolved
                            // secondary draw with its probability correction.
                            self.samples = Some(texture(device, [POOL_SIDE, 4 * POOL_SIDE])?);
                        }
                        let image = self
                            .samples
                            .as_ref()
                            .ok_or_else(|| invalid("missing light sample storage"))?;
                        let target = b.overwrite_texture(image)?;
                        b.record(
                            frame.programs.get(
                                Pass::Samples,
                                [POOL_SIDE; 2],
                                Layout::default(),
                                None,
                            )?,
                            &[config, raw, emitters, distribution, sky, target],
                        )?;
                        frame.samples = Some(target);
                    }
                }
                Stage::Geometry => {
                    let target = b.overwrite_texture(&self.current.reservoirs)?;
                    initial = Some(target);
                    if let Some(work) = work {
                        let (main, front) = work.reset(&mut b)?;
                        queue = Some(main);
                        frame.front_queue = front;
                    }
                    let mut attrs = vec![receivers, old_g, old_r, target];
                    if let Some(t) = &guides {
                        attrs.extend(t.guides);
                    }
                    if frame.programs.types.enclosed {
                        attrs.push(ready(queue)?);
                    }
                    g = Some(frame.run(
                        &mut b,
                        Pass::GBuffer(guides.is_some()),
                        &attrs,
                        &self.current.g,
                    )?);
                }
                Stage::Direct => {
                    let mut di = vec![receivers, ready(g)?, ready(initial)?];
                    let penumbra = signal(0);
                    di.extend(penumbra);
                    direct = Some(frame.run(
                        &mut b,
                        Pass::Direct(penumbra.is_some()),
                        &di,
                        &self.direct,
                    )?);
                }
                Stage::Shadow => {
                    shadow = self
                        .filters
                        .record(&mut b, guides.as_ref(), Signal::Penumbra)?;
                }
                Stage::Ambient => {
                    reflect = self
                        .rays
                        .as_ref()
                        .map(|r| b.overwrite_texture(r))
                        .transpose()?;
                    let mut ao = vec![receivers, ready(g)?, ready(direct)?];
                    ao.extend(queue);
                    ao.extend(reflect);
                    // With cascades, pack direct and indirect diffuse together
                    // after the indirect solve for a single REBLUR pass.
                    let packed = if modules.indirect { None } else { signal(2) };
                    ao.extend(packed);
                    ambient = Some(frame.run_with_filter(
                        &mut b,
                        Pass::Ambient(shadow.is_some(), packed.is_some(), plan.secondary),
                        &ao,
                        shadow,
                        &self.ambient,
                    )?);
                }
                Stage::Indirect => {
                    let probes = super::probes::Probes::acquire(
                        &mut self.probes,
                        device,
                        size,
                        settings.indirect,
                    )?;
                    let table = probes.reset(&mut b)?;
                    let g = ready(g)?;
                    let mut args = vec![receivers, g, table, ready(queue)?, ready(reflect)?];
                    if sheet_guides {
                        let pose = if !layout.software
                            && input.previous.is_some()
                            && let Some((_, Some(snapshot))) = hits.prior_view()
                        {
                            b.import_texture(&snapshot.texture)?
                        } else {
                            receivers
                        };
                        args.extend([pose, ready(direct)?]);
                        args.extend(
                            guides
                                .as_ref()
                                .ok_or_else(|| invalid("missing diffuse guides"))?
                                .guides,
                        );
                    }
                    if frame.programs.types.front_probes == FrontProbes::SplitFirstHit {
                        frame.trace_front_hits(&mut b, receivers, g)?;
                    }
                    b.profile_group("Hybrid indirect / Probe trace");
                    let ray = frame.run(&mut b, Pass::Probe(sheet_guides), &args, &probes.ray)?;
                    b.profile_group("Hybrid indirect / Merge intervals");
                    for level in (0..settings.indirect.levels).rev() {
                        let params = b.buffer(bytemuck::bytes_of(&[level, 0, 0, 0]).to_vec())?;
                        let merge = frame.programs.get(Pass::Merge, size, layout, None)?;
                        b.record(merge, &[config, raw, receivers, g, table, params])?;
                    }
                    grid = Some(table);
                    bounce_ray = Some(ray);
                }
                Stage::RestirGi => {
                    let settings = settings
                        .restir_gi
                        .ok_or_else(|| invalid("missing ReSTIR GI settings"))?;
                    let fields =
                        super::restir_gi::History::acquire(&mut self.restir_gi, device, size)?;
                    let (positions, records, options) = fields.bind(
                        &mut b,
                        settings,
                        input.index,
                        input.reservoir_history(),
                        gi_source
                            .as_ref()
                            .ok_or_else(|| invalid("missing ReSTIR GI source"))?,
                    )?;
                    let inputs = [receivers, ready(g)?, old_g, positions, records, options];
                    let pass = if settings.history > 0 {
                        let candidate = Pass::RestirGiCandidate;
                        let mut args = vec![frame.config, frame.raw];
                        args.extend_from_slice(&inputs);
                        args.extend(frame.lighting);
                        if frame.programs.types.for_pass(candidate).proposals == Proposals::Pool {
                            args.push(
                                frame
                                    .samples
                                    .ok_or_else(|| invalid("missing GI proposals"))?,
                            );
                        }
                        args.extend_from_slice(&frame.geometry);
                        b.profile_group("Hybrid indirect / ReSTIR GI candidate");
                        b.record(
                            frame.programs.get(candidate, size, frame.scene, None)?,
                            &args,
                        )?;
                        b.profile_group("Hybrid indirect / ReSTIR GI resampling");
                        Pass::RestirGiResolve
                    } else {
                        Pass::RestirGi
                    };
                    bounce_ray = Some(frame.run(&mut b, pass, &inputs, &fields.signal)?);
                    if guided_transmission {
                        pixel_gi_output = Some(fields.signal.clone());
                    }
                }
                Stage::OrcaSharc => {
                    let settings = settings
                        .orca_sharc
                        .ok_or_else(|| invalid("missing ORCA + SHaRC settings"))?;
                    let cache = self.orca_sharc.get_or_insert_with(Default::default);
                    let plan = cache.prepare(device, size, settings)?;
                    let fields = cache.begin(
                        &mut b,
                        plan,
                        settings.bounces,
                        gi_source
                            .as_ref()
                            .ok_or_else(|| invalid("missing GI source"))?,
                        cache_eye.ok_or_else(|| invalid("missing ORCA camera position"))?,
                        input.reservoir_history(),
                    )?;
                    let geometry = ready(g)?;
                    b.profile_group("Hybrid indirect / ORCA + SHaRC seeds");
                    let seeds = frame.run(
                        &mut b,
                        Pass::OrcaSharc(true),
                        &[receivers, geometry, fields.table, fields.options],
                        fields.seeds,
                    )?;
                    fields.resolve(&mut b)?;
                    b.profile_group("Hybrid indirect / ORCA reconstruction");
                    bounce_ray = Some(frame.run(
                        &mut b,
                        Pass::OrcaSharc(false),
                        &[receivers, geometry, fields.table, fields.options, seeds],
                        fields.signal,
                    )?);
                    if guided_transmission {
                        pixel_gi_output = Some(fields.signal.clone());
                    }
                }
                Stage::Nrc => {
                    let settings = settings
                        .nrc
                        .ok_or_else(|| invalid("missing NRC GI settings"))?;
                    let cache = self
                        .nrc
                        .as_ref()
                        .ok_or_else(|| invalid("missing NRC GI state"))?;
                    let network = cache
                        .state
                        .current()
                        .ok_or_else(|| invalid("missing NRC GI network"))?;
                    let prefix = cache
                        .prefix
                        .as_ref()
                        .ok_or_else(|| invalid("missing NRC GI prefix"))?;
                    let records = b.overwrite_texture(&network.records)?;
                    let options = b.buffer(
                        bytemuck::cast_slice(&[
                            settings.bounces,
                            u32::from(cache.training_frames >= settings.training_frames),
                        ])
                        .to_vec(),
                    )?;
                    b.profile_group("Hybrid indirect / NRC trace");
                    let prefix = frame.run(
                        &mut b,
                        Pass::NrcTrace,
                        &[receivers, ready(g)?, records, options],
                        prefix,
                    )?;
                    b.profile_group("Hybrid indirect / NRC update and query");
                    bounce_ray = Some(network.record(&mut b, records, prefix, input.index)?);
                    nrc_distance = Some(prefix);
                    if guided_transmission {
                        pixel_gi_output = Some(network.output.clone());
                    }
                }
                Stage::Diffuse => {
                    if let Some(output) = &pixel_gi_output {
                        let pose = if let Some((_, Some(snapshot))) = hits.prior_view() {
                            b.import_texture(&snapshot.texture)?
                        } else {
                            receivers
                        };
                        let [motion, normal, depth] = guides
                            .as_ref()
                            .ok_or_else(|| invalid("missing transmission guides"))?
                            .guides;
                        // NRC can alias its prefix after the SDK has read it.
                        // Other GI providers keep hit distance in their signal.
                        let rear =
                            if let Some(prefix) = nrc_distance {
                                prefix
                            } else {
                                b.overwrite_texture(self.transmission.as_ref().ok_or_else(
                                    || invalid("missing transmission lighting texture"),
                                )?)?
                            };
                        transmission = Some(rear);
                        b.profile_group("Hybrid optics / Transmission receivers");
                        bounce_ray = Some(frame.run(
                            &mut b,
                            Pass::RearTransmission,
                            &[
                                receivers,
                                ready(g)?,
                                ready(queue)?,
                                rear,
                                pose,
                                ready(direct)?,
                                motion,
                                normal,
                                depth,
                            ],
                            output,
                        )?);
                    }
                    if let Some(ray) = bounce_ray {
                        b.profile_group("Hybrid diffuse denoise / Pack signal");
                        let g = ready(g)?;
                        let d = ready(direct)?;
                        let ao = ready(ambient)?;
                        let guide = nrc_distance.or(transmission).or(reflect).unwrap_or(ao);
                        let images = guides
                            .as_ref()
                            .ok_or_else(|| invalid("missing hybrid diffuse guides"))?;
                        let depth = images.guides[2];
                        let signal = images.input;
                        let args: &[_] = if let Some(table) = grid {
                            &[g, d, ao, receivers, table, ray, guide, depth, signal]
                        } else {
                            &[g, d, ao, receivers, ray, guide, depth, signal]
                        };
                        frame.multi(&mut b, Pass::DiffuseSignal, args)?;
                    }
                    // Ambient has consumed SIGMA's transient output.
                    b.profile_group("Hybrid diffuse denoise / Filter");
                    diffuse = self
                        .filters
                        .record(&mut b, guides.as_ref(), Signal::Diffuse)?;
                }
                Stage::Base => {
                    let mut args = vec![ready(g)?, ready(direct)?, ready(ambient)?, receivers];
                    args.extend(grid);
                    args.extend(bounce_ray);
                    base = Some(frame.run_with_filter(
                        &mut b,
                        Pass::Base {
                            diffuse: diffuse.is_some(),
                            indirect: bounce_ray.is_some(),
                        },
                        &args,
                        diffuse,
                        &self.base,
                    )?);
                }
                Stage::Optics => {
                    if cascade_transmission {
                        // Cascades already wrote rear lighting and its guides in the probe
                        // dispatch. Only unfiltered optical residuals need this image.
                        let residual = self
                            .transmission
                            .as_ref()
                            .ok_or_else(|| invalid("missing transmission residual texture"))?;
                        transmission = Some(b.overwrite_texture(residual)?);
                    }
                    if self.optics.is_none() {
                        self.optics = Some([texture(device, size)?, texture(device, size)?]);
                    }
                    let pair = self
                        .optics
                        .as_ref()
                        .ok_or_else(|| invalid("missing hybrid optics"))?;
                    let pass = if split_optics {
                        OpticalPass::Reflect
                    } else {
                        OpticalPass::Unified
                    };
                    let g = ready(g)?;
                    let queue = ready(queue)?;
                    let reflect = ready(reflect)?;
                    let mut args = vec![receivers, g, ready(base)?, queue, reflect];
                    if diffuse.is_some() {
                        args.push(ready(bounce_ray.or(ambient))?);
                    }
                    // The diffuse filter consumed rear lighting. Reuse the
                    // same storage for the residual optical transmission.
                    args.extend(transmission);
                    let records = frame.run_with_filter(
                        &mut b,
                        Pass::Optics(diffuse.is_some(), pass),
                        &args,
                        diffuse,
                        &pair[0],
                    )?;
                    optical = Some(records);
                    b.profile_group("Hybrid optics / Resolve");
                    resolved = Some(if settings.view == super::ViewMode::ReflectionSource {
                        // Filtering labels would invent hits on unsampled pixels.
                        reflect
                    } else if let Some(target) = signal(1) {
                        let [motion, normal, depth] = guides
                            .as_ref()
                            .ok_or_else(|| invalid("missing specular guides"))?
                            .guides;
                        let mut args = vec![
                            g, reflect, records, queue, target, receivers, motion, normal, depth,
                        ];
                        if frame.programs.types.direct_specular_plane != 0 {
                            args.push(ready(direct)?);
                        }
                        args.extend(transmission);
                        frame.run(&mut b, Pass::Resolve(true), &args, &pair[1])?
                    } else {
                        frame.run(&mut b, Pass::Resolve(false), &[g, reflect], &pair[1])?
                    });
                }
                Stage::Specular => {
                    // Base and Optics have consumed RELAX's transient scratch.
                    specular = self
                        .filters
                        .record(&mut b, guides.as_ref(), Signal::Specular)?;
                }
                Stage::Compose => {
                    let direct = ready(direct)?;
                    let base = ready(base)?;
                    let g = ready(g)?;
                    let records = optical.unwrap_or(direct);
                    let reflection = resolved.unwrap_or(base);
                    if fuse_guides {
                        packed_guides = self.aa.guide_outputs(&mut b)?;
                    }
                    if let Some(targets) = packed_guides {
                        let virtual_image = guides
                            .as_ref()
                            .filter(|_| sheet_guides)
                            .map(|t| [t.guides[0], t.guides[2]]);
                        let mut args = vec![receivers, g, base, records, reflection];
                        args.extend(virtual_image.into_iter().flatten());
                        args.extend(targets);
                        args.extend(transmission);
                        b.profile_group("Hybrid compose and external guides");
                        frame.multi_filtered(
                            &mut b,
                            Pass::ComposeGuides(specular.is_some(), virtual_image.is_some()),
                            &args,
                            specular,
                        )?;
                    } else {
                        let mut args = vec![
                            receivers,
                            g,
                            direct,
                            ready(ambient)?,
                            base,
                            records,
                            reflection,
                        ];
                        args.extend(transmission);
                        hdr = Some(frame.run_with_filter(
                            &mut b,
                            Pass::Compose(specular.is_some()),
                            &args,
                            specular,
                            &self.color,
                        )?);
                    }
                }
                Stage::Reconstruction => {
                    let source = if let Some(targets) = packed_guides {
                        ReconstructionSource::Prepared(targets)
                    } else {
                        ReconstructionSource::Color {
                            images: [receivers, ready(g)?, ready(hdr)?, old_g],
                            virtual_guides: guides
                                .as_ref()
                                .filter(|_| sheet_guides)
                                .map(|t| [t.guides[0], t.guides[2]]),
                        }
                    };
                    self.aa.record(device, &mut b, &mut frame, input, source)?;
                }
            }
        }
        jobs.push(b.submit()?.measured("Hybrid lighting", start, 0));
        if settings.nrc.is_some()
            && let Some(cache) = &mut self.nrc
        {
            cache.end()?;
        }
        if let Some(history) = &mut self.restir_gi {
            history.publish(gi_source);
        } else if let (Some(cache), Some(source), Some(eye)) =
            (&mut self.orca_sharc, gi_source, cache_eye)
        {
            cache.publish(source, eye);
        }
        std::mem::swap(&mut self.previous, &mut self.current);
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
