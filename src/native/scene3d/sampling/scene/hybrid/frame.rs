//! All frame attachments are resident. The temporal pair rotates only after
//! the entire frame has been recorded. Never alias a pass input with its output.
use super::super::{GpuLights, GpuVisibility, Light, LightKind, Result, SamplingDevice, invalid};
use super::Denoiser;
use super::program::{
    Cutouts, LightingTypes, LocalLighting, POOL_SIDE, Proposals, Surface, SurfaceLayout,
};
use super::{Mat4, Previous, PrimaryCamera, Settings, View, program::Programs};
use crate::native::runtime::reconstruction::nrd_sdk::Camera;
use crate::scene3d::passes::hybrid::{
    ambient as contact, base as base_pass,
    bindings::Frame,
    compose, denoise, direct as direct_pass, geometry as gbuffer_pass,
    graph::{HybridGraph, Modules, Reconstruction as ReconstructionStage, Stage},
    light_proposals, nrc, optics, orca,
    queue::Work,
    reconstruction::{self, Reconstruction},
    required as ready, restir_gi, sharc,
};
use crate::scene3d::sampling::{Domain, Sequence, Sequences, resident::texture};
use crate::{NativeShaderBatch, NativeSubmission, NativeTexture};
use std::rc::{Rc, Weak};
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
    translation_only: Option<(Weak<()>, bool)>,
    local_emitters: super::emitters::LocalEmitters,
    strata: Option<NativeTexture>,
    storage: SurfaceLayout,
    samples: Option<NativeTexture>,
    current: Images,
    previous: Images,
    direct: NativeTexture,
    ambient: NativeTexture,
    restir_gi: Option<super::restir_gi::History>,
    orca_sharc: Option<super::orca_sharc::Cache>,
    nrc: Option<super::nrc::Cache>,
    queue: Option<Work>,
    base: NativeTexture,
    optics: Option<optics::Images>,
    transmission: Option<NativeTexture>,
    rays: Option<NativeTexture>,
    graph: HybridGraph,
    color: NativeTexture,
    aa: Reconstruction,
    filters: denoise::Filters,
    pub(super) active: [Denoiser; 3],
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
        [reuse_slots, matte_capacity]: [u32; 2],
        split_optics: bool,
        guided_transmission: bool,
        local_emitters: (&[[u32; 4]], u32),
    ) -> Result<Vec<u8>> {
        let mut raw = vec![[0u32; 4]; super::filters::TABLE_START];
        raw[super::filters::FILTER_START..].copy_from_slice(&self.settings.filters.rows());
        raw[super::filters::TABLE_START - 1][3] = u32::from(guided_transmission);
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
            u32::from(s.pixel_gi()),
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
        raw[5] = [0., s.occlusion.contact, s.occlusion.thickness, r.thickness].map(f32::to_bits);
        raw[5][0] = matte_capacity;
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
            // World-space base pitch for optical reuse and support tests.
            0.5f32.to_bits(),
            0,
            0,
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
            u32::from(s.view == super::ViewMode::Beauty) | (u32::from(guided_transmission) << 1),
            active[2] as u32,
        ];
        // Screen-space colors are valid only if camera and continuation
        // rays see the same set of instances.
        raw[24][1..3].copy_from_slice(&self.output_size);
        raw[24][3] = reuse_slots;
        raw[33][1] = s.glass_diffuse_reduction.unwrap_or_default().to_bits();
        raw[33][2] = s.adaptive_reflection_rate.unwrap_or_default().to_bits();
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
        // Row 40.w is zero when disabled, one for static or software
        // geometry, or the absolute pose-range table offset (M1, D81).
        if guided_transmission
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
            translation_only: None,
            local_emitters: super::emitters::LocalEmitters::default(),
            strata: None,
            storage: SurfaceLayout::Constant,
            samples: None,
            current: Images::new(device, size)?,
            previous: Images::new(device, size)?,
            direct: texture(device, [w, h * 2])?,
            ambient: texture(device, size)?,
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
            filters: denoise::Filters::default(),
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
            + self.queue.as_ref().map_or(0, Work::bytes)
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
            + self.optics.as_ref().map_or(0, optics::Images::bytes)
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
    pub fn adaptive_work(&self, settings: &super::Settings) -> super::AdaptiveWork {
        super::AdaptiveWork {
            glass_diffuse: settings.pixel_gi() && self.programs.types.separate_transmission,
            rough_reflection: settings.pixel_gi()
                && settings.reflections.is_some()
                && self.active[1] == Denoiser::Nrd
                && settings.filters.nrd.reblur.reconstruction as u32 != 0,
            gi_continuation: settings.restir_gi.is_some_and(|gi| gi.bounces > 1),
        }
    }

    pub const fn nrc_checkerboard(&self) -> bool {
        self.filters.checkerboard()
    }

    fn translation_only_geometry(&mut self, world: super::World<'_>) -> bool {
        let super::World::Device(scene) = world else {
            return false;
        };
        if scene.motion.is_some() || scene.stream_slots != 0 {
            return false;
        }
        // Secondary rays can reach off-screen geometry. Check every bound
        // instance when a new scene revision invalidates the proof.
        let identity = Rc::downgrade(&scene.identity);
        if let Some((_, eligible)) = self
            .translation_only
            .as_ref()
            .filter(|(checked, _)| checked.ptr_eq(&identity))
        {
            return *eligible;
        }
        let eligible = scene
            .keys
            .iter()
            .all(|key| super::super::reference::is_translation_only(key.model));
        self.translation_only = Some((identity, eligible));
        eligible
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
            deferred_matte: false,
            deferred_rear_matte: false,
            nrc_signal: settings.nrc.is_some(),
            nrc_checkerboard: false,
            separate_transmission: false,
            gi_continuation_roulette: settings
                .restir_gi
                .is_some_and(|gi| gi.continuation_roulette && gi.bounces > 1),
            adaptive_gi_continuation: settings.adaptive_gi_continuation.is_some(),
            local_lighting: LocalLighting::Off,
            direct_specular_plane: 0,
            adaptive_glass: false,
            adaptive_reflection: settings.adaptive_reflection_rate.is_some(),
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
            // The query cache validates instance rows. The shader can omit
            // the per-hit bounds query once this palette covers those rows.
            bound_material_rows: device.context.backend() == crate::NativeBackend::Dx12
                && matches!(input.world, super::World::Device(q) if q.material_count <= palette.solid_rows.len()),
            scattering: !palette.no_scattering,
            dispersive: palette.has_dispersion,
            open_media_only: !layout.software
                && device.context.backend() == crate::NativeBackend::Dx12
                && !palette.has_closed_volumes,
            no_thin_shadow_materials: !layout.software
                && device.context.backend() == crate::NativeBackend::Dx12
                && palette.no_thin_shadow_materials,
            translation_only_geometry: device.context.backend() == crate::NativeBackend::Dx12
                && (settings.reflections.is_some() || settings.restir_gi.is_some())
                && self.translation_only_geometry(input.world),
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
        self.active = self.filters.configure(
            device,
            size,
            settings,
            input.key.is_some(),
            set.active != 0 && !single_delta,
        )?;
        self.programs.types.nrc_checkerboard = self.filters.checkerboard();
        let (local_emitters, primary_emitters) = if self.active[1] == Denoiser::Nrd
            && self.active[2] == Denoiser::Nrd
            && settings.view == super::ViewMode::Beauty
            && settings.pixel_gi()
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
            && settings.pixel_gi()
            && settings.reflections.is_some();
        let rear_guides = reuse
            && self.active[2] == Denoiser::Nrd
            && (layout.software || input.previous.is_none() || hits.prior_view().is_some());
        // The pane's diffuse slot is free for the rear receiver. Keep its
        // reflection on the foreground specular guides (D1, D81).
        let guided_transmission = rear_guides && replace_transmission;
        let mut modules = Modules {
            local_proposals: !local_emitters.is_empty(),
            light_pool: samples,
            reconstruction: ReconstructionStage::Off,
            restir_gi: settings.restir_gi.is_some(),
            restir_reuse: settings.restir_gi.is_some_and(|gi| gi.history > 0),
            orca_sharc: settings.orca_sharc.is_some(),
            nrc: settings.nrc.is_some(),
            optics: settings.reflections.is_some(),
            split_optics: false,
            optical_matte: false,
            rear_receivers: guided_transmission,
            rear_matte: false,
            shadow: self.active[0] == Denoiser::Nrd,
            diffuse: self.active[2] == Denoiser::Nrd,
            specular: self.active[1] == Denoiser::Nrd,
        };
        if !modules.optics {
            self.optics = None;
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
        let reconstruction = reconstruction::Request {
            mode: if settings.temporal() {
                settings.anti_aliasing
            } else {
                super::AntiAliasing::Off
            },
            output: input.output_size,
            view: input.view,
            jitter: input.jitter,
            history: input.previous.is_some(),
            index: input.index,
        };
        self.aa.prepare(device, size, reconstruction)?;
        let fuse_guides = self.aa.vendor()
            && settings.view == super::ViewMode::Beauty
            && palette.program.is_none();
        modules.reconstruction = match &self.aa {
            Reconstruction::Off => ReconstructionStage::Off,
            Reconstruction::Tsr { .. } => ReconstructionStage::Tsr,
            Reconstruction::External(_) => ReconstructionStage::Vendor {
                fused_guides: fuse_guides,
            },
        };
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
        self.programs.types.adaptive_glass =
            guided_transmission && settings.glass_diffuse_reduction.is_some();
        self.programs.types.separate_transmission = guided_transmission;
        if guided_transmission && !modules.nrc {
            if self.transmission.is_none() {
                self.transmission = Some(texture(device, size)?);
            }
        } else {
            self.transmission = None;
        }
        let defer_raw_matte = matches!(
            device.context.backend(),
            crate::NativeBackend::Dx12 | crate::NativeBackend::Vulkan
        ) && self.programs.types.ray_generation
            && settings.view == super::ViewMode::Beauty
            && modules.restir_gi
            && transmission
            && palette.has_glass
            && !palette.has_dispersion
            && self.active[1..] == [Denoiser::Off; 2];
        // Keep full-quality paths, but decouple the open-interface walk from
        // the receiver's independent diffuse continuation (Laine et al. 2013).
        let defer_guided_matte = guided_transmission
            && self.programs.types.open_media_only
            && self.programs.types.ray_generation
            && settings.view == super::ViewMode::Beauty
            && modules.restir_gi
            && !palette.has_dispersion
            && !self.programs.types.adaptive_glass;
        let work = if modules.optics {
            if self.rays.is_none() {
                self.rays = Some(texture(device, size)?);
            }
            Some(Work::acquire(
                &mut self.queue,
                device,
                size,
                reuse,
                if defer_raw_matte || defer_guided_matte {
                    settings.rear_matte_queue_mib
                } else {
                    0
                },
            )?)
        } else {
            self.rays = None;
            self.queue = None;
            None
        };
        let [reuse_slots, matte_capacity] =
            work.map_or([0, 0], |work| [work.slots, work.matte_capacity]);
        self.programs.types.deferred_matte = defer_raw_matte && matte_capacity != 0;
        self.programs.types.deferred_rear_matte = defer_guided_matte && matte_capacity != 0;
        modules.split_optics = split_optics;
        modules.optical_matte = self.programs.types.deferred_matte;
        modules.rear_matte = self.programs.types.deferred_rear_matte;
        let plan = self.graph.plan(modules)?;
        let raw = b.buffer(input.uniforms(
            hits,
            self.active,
            [reuse_slots, matte_capacity],
            split_optics,
            guided_transmission,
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
        };
        let guides = self.filters.begin(
            &mut b,
            denoise::FrameCamera {
                current: Camera {
                    view: input.view.camera.to_cols_array(),
                    projection: input.projection.to_cols_array(),
                    jitter: input.jitter.map(|j| -j),
                },
                history: input.previous.is_some(),
                key: input.key,
                index: input.index,
                settings: input.settings.filters.nrd,
            },
        )?;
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
        let mut g = None;
        let mut initial = None;
        let mut direct = None;
        let mut shadow = None;
        let mut ambient = None;
        let mut bounce_ray = None;
        let mut nrc_distance = None;
        let mut pixel_gi_output = None;
        let mut transmission = None;
        let mut diffuse = None;
        let mut base = None;
        let mut optical = None;
        let mut optical_inputs = None;
        let mut resolved = None;
        let mut specular = None;
        let mut composed = None;
        let mut vendor_guides = None;
        let mut vendor_result = None;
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
        // SHaRC owns the cache borrow from seed tracing through ORCA.
        let mut orca_state = Some(&mut self.orca_sharc);
        let mut sharc_cleared = None;
        let mut sharc_seeds = None;
        let mut sharc_resolved = None;
        let mut sharc_cache = None;
        let mut restir_bindings = None;
        let mut nrc_trace = None;
        for &stage in plan.passes() {
            b.profile_group(stage.profile_name());
            match stage {
                Stage::LocalProposals => {
                    light_proposals::local(&mut b, &mut frame, device, &mut self.strata)?;
                }
                Stage::LightPool => {
                    light_proposals::pool(&mut b, &mut frame, device, &mut self.samples)?;
                }
                Stage::ClearQueue => {
                    queue = Some(
                        work.ok_or_else(|| invalid("missing hybrid work list"))?
                            .reset(&mut b)?,
                    );
                }
                Stage::Geometry => {
                    let [geometry, reservoirs] = gbuffer_pass::record(
                        &mut b,
                        &mut frame,
                        [receivers, old_g, old_r],
                        guides.as_ref().map(|t| t.guides),
                        queue,
                        gbuffer_pass::Targets {
                            geometry: &self.current.g,
                            reservoirs: &self.current.reservoirs,
                        },
                    )?;
                    g = Some(geometry);
                    initial = Some(reservoirs);
                }
                Stage::Direct => {
                    direct = Some(direct_pass::record(
                        &mut b,
                        &mut frame,
                        [receivers, ready(g)?, ready(initial)?],
                        signal(0),
                        &self.direct,
                    )?);
                }
                Stage::Shadow => {
                    shadow = self.filters.shadow(&mut b, guides.as_ref())?;
                }
                Stage::Ambient => {
                    let (contact, reflection) = contact::record(
                        &mut b,
                        &mut frame,
                        contact::Inputs {
                            receivers,
                            geometry: ready(g)?,
                            direct: ready(direct)?,
                            queue,
                            reflection_target: self.rays.as_ref(),
                            diffuse_signal: if modules.pixel_gi() { None } else { signal(2) },
                            filtered_shadow: shadow,
                        },
                        &self.ambient,
                    )?;
                    ambient = Some(contact);
                    reflect = reflection;
                }
                Stage::RestirGi | Stage::RestirCandidates => {
                    let bindings = restir_gi::bind(
                        &mut b,
                        device,
                        size,
                        &mut self.restir_gi,
                        [receivers, ready(g)?, old_g],
                        restir_gi::Request {
                            settings: settings
                                .restir_gi
                                .ok_or_else(|| invalid("missing ReSTIR GI settings"))?,
                            continuation: settings.adaptive_gi_continuation.unwrap_or(1.),
                            frame: input.index,
                            history: input.reservoir_history(),
                            source: gi_source
                                .as_ref()
                                .ok_or_else(|| invalid("missing ReSTIR GI source"))?,
                        },
                    )?;
                    if stage == Stage::RestirCandidates {
                        restir_gi::candidates(&mut b, &mut frame, &bindings)?;
                        restir_bindings = Some(bindings);
                    } else {
                        bounce_ray = Some(restir_gi::trace(&mut b, &mut frame, &bindings)?);
                        if guided_transmission {
                            pixel_gi_output = Some(bindings.signal);
                        }
                    }
                }
                Stage::RestirResample => {
                    let bindings = restir_bindings
                        .take()
                        .ok_or_else(|| invalid("missing ReSTIR GI candidates"))?;
                    bounce_ray = Some(restir_gi::resample(&mut b, &mut frame, &bindings)?);
                    if guided_transmission {
                        pixel_gi_output = Some(bindings.signal);
                    }
                }
                Stage::SharcClear => {
                    let settings = settings
                        .orca_sharc
                        .ok_or_else(|| invalid("missing ORCA + SHaRC settings"))?;
                    let cache = orca_state
                        .take()
                        .ok_or_else(|| invalid("SHaRC seed pass repeated"))?
                        .get_or_insert_with(Default::default);
                    sharc_cleared = Some(sharc::clear(
                        &mut b,
                        device,
                        size,
                        cache,
                        sharc::Request {
                            settings,
                            source: gi_source
                                .as_ref()
                                .ok_or_else(|| invalid("missing GI source"))?,
                            eye: cache_eye
                                .ok_or_else(|| invalid("missing ORCA camera position"))?,
                            history: input.reservoir_history(),
                        },
                    )?);
                }
                Stage::SharcSeeds => {
                    let cache = sharc_cleared
                        .take()
                        .ok_or_else(|| invalid("missing SHaRC clear"))?;
                    sharc_seeds = Some(sharc::trace_seeds(
                        &mut b,
                        &mut frame,
                        [receivers, ready(g)?],
                        cache,
                    )?);
                }
                Stage::SharcUpdate => {
                    let seeds = sharc_seeds
                        .take()
                        .ok_or_else(|| invalid("missing SHaRC seeds"))?;
                    sharc_resolved = Some(sharc::update(&mut b, seeds)?);
                }
                Stage::SharcPublish => {
                    let resolved = sharc_resolved
                        .take()
                        .ok_or_else(|| invalid("missing SHaRC resolve"))?;
                    sharc_cache = Some(sharc::publish(&mut b, resolved)?);
                }
                Stage::Orca => {
                    let cache = sharc_cache
                        .take()
                        .ok_or_else(|| invalid("missing updated SHaRC cache"))?;
                    let signal = cache.signal();
                    bounce_ray = Some(orca::reconstruct(
                        &mut b,
                        &mut frame,
                        [receivers, ready(g)?],
                        &cache,
                        signal,
                    )?);
                    if guided_transmission {
                        pixel_gi_output = Some(signal.clone());
                    }
                }
                Stage::NrcTrace => {
                    nrc_trace = Some(nrc::trace(
                        &mut b,
                        &mut frame,
                        self.nrc
                            .as_ref()
                            .ok_or_else(|| invalid("missing NRC GI state"))?,
                        [receivers, ready(g)?],
                        settings
                            .nrc
                            .ok_or_else(|| invalid("missing NRC GI settings"))?,
                    )?);
                }
                Stage::NrcUpdate => {
                    let trace = nrc_trace
                        .take()
                        .ok_or_else(|| invalid("missing NRC trace records"))?;
                    nrc_distance = Some(trace.distance);
                    let (result, image) = nrc::update(
                        &mut b,
                        self.nrc
                            .as_ref()
                            .ok_or_else(|| invalid("missing NRC GI state"))?,
                        trace,
                        input.index,
                    )?;
                    bounce_ray = Some(result);
                    if guided_transmission {
                        pixel_gi_output = Some(image.clone());
                    }
                }
                Stage::RearReceivers => {
                    let output = pixel_gi_output
                        .as_ref()
                        .ok_or_else(|| invalid("missing indirect signal for transmission"))?;
                    let prior_pose = if let Some((_, Some(snapshot))) = hits.prior_view() {
                        b.import_texture(&snapshot.texture)?
                    } else {
                        receivers
                    };
                    let (ray, rear) = optics::rear_receivers(
                        &mut b,
                        &mut frame,
                        optics::RearInputs {
                            receivers,
                            geometry: ready(g)?,
                            queue: ready(queue)?,
                            prior_pose,
                            direct: ready(direct)?,
                            guides: guides
                                .as_ref()
                                .ok_or_else(|| invalid("missing transmission guides"))?
                                .guides,
                            reusable_prefix: nrc_distance,
                            transmission: self.transmission.as_ref(),
                        },
                        output,
                    )?;
                    bounce_ray = Some(ray);
                    transmission = Some(rear);
                }
                Stage::RearMatte => {
                    let output = pixel_gi_output
                        .as_ref()
                        .ok_or_else(|| invalid("missing indirect signal for rear continuation"))?;
                    bounce_ray = Some(optics::rear_matte(
                        &mut b,
                        &mut frame,
                        [receivers, ready(queue)?, ready(transmission)?],
                        output,
                    )?);
                }
                Stage::PackDiffuse => {
                    denoise::Filters::pack_diffuse(
                        &mut b,
                        &mut frame,
                        guides
                            .as_ref()
                            .ok_or_else(|| invalid("missing hybrid diffuse guides"))?,
                        [
                            ready(g)?,
                            ready(direct)?,
                            receivers,
                            ready(bounce_ray)?,
                            ready(nrc_distance.or(transmission).or(reflect).or(ambient))?,
                        ],
                    )?;
                }
                Stage::Diffuse => {
                    diffuse = self.filters.diffuse(&mut b, guides.as_ref())?;
                }
                Stage::Base => {
                    base = Some(base_pass::record(
                        &mut b,
                        &mut frame,
                        [ready(g)?, ready(direct)?, ready(ambient)?, receivers],
                        bounce_ray,
                        diffuse,
                        &self.base,
                    )?);
                }
                Stage::Optics => {
                    let target = optics::Images::acquire(&mut self.optics, device, size)?;
                    let diffuse = match diffuse {
                        Some(filtered) => Some((filtered, ready(bounce_ray.or(ambient))?)),
                        None => None,
                    };
                    let inputs = optics::TraceInputs {
                        receivers,
                        geometry: ready(g)?,
                        base: ready(base)?,
                        queue: ready(queue)?,
                        reflection: ready(reflect)?,
                        diffuse,
                        transmission,
                    };
                    optical = Some(optics::trace(
                        &mut b,
                        &mut frame,
                        inputs,
                        split_optics,
                        target,
                    )?);
                    optical_inputs = Some(inputs);
                }
                Stage::OpticalContinuation => {
                    optics::continue_trace(
                        &mut b,
                        &mut frame,
                        optical_inputs.ok_or_else(|| invalid("missing optical inputs"))?,
                        ready(optical)?,
                    )?;
                }
                Stage::OpticalMatte => {
                    let target = self
                        .optics
                        .as_ref()
                        .ok_or_else(|| invalid("missing hybrid optics"))?;
                    optical = Some(optics::matte(
                        &mut b,
                        &mut frame,
                        [receivers, ready(queue)?],
                        target,
                    )?);
                }
                Stage::OpticalResolve => {
                    let target = self
                        .optics
                        .as_ref()
                        .ok_or_else(|| invalid("missing hybrid optics"))?;
                    let specular_signal = if let Some(signal) = signal(1) {
                        Some((
                            signal,
                            guides
                                .as_ref()
                                .ok_or_else(|| invalid("missing specular guides"))?
                                .guides,
                        ))
                    } else {
                        None
                    };
                    let direct_specular = if specular_signal.is_some()
                        && frame.programs.types.direct_specular_plane != 0
                    {
                        Some(ready(direct)?)
                    } else {
                        None
                    };
                    resolved = Some(optics::resolve(
                        &mut b,
                        &mut frame,
                        optics::ResolveInputs {
                            receivers,
                            geometry: ready(g)?,
                            records: ready(optical)?,
                            queue: ready(queue)?,
                            reflection: ready(reflect)?,
                            signal: specular_signal,
                            direct_specular,
                            transmission,
                            view: settings.view,
                        },
                        target,
                    )?);
                }
                Stage::Specular => {
                    // Base and Optics have consumed RELAX's transient scratch.
                    specular = self.filters.specular(&mut b, guides.as_ref())?;
                }
                Stage::Compose => {
                    composed = Some(compose::record(
                        &mut b,
                        &mut frame,
                        compose::Inputs {
                            receivers,
                            geometry: ready(g)?,
                            direct: ready(direct)?,
                            ambient: ready(ambient)?,
                            base: ready(base)?,
                            optical,
                            resolved,
                            specular,
                            transmission,
                            virtual_guides: guides
                                .as_ref()
                                .filter(|_| guided_transmission)
                                .map(|t| [t.guides[0], t.guides[2]]),
                        },
                        fuse_guides.then_some(&self.aa),
                        &self.color,
                    )?);
                }
                Stage::Temporal => {
                    let Some(compose::Output::Color(hdr)) = composed.take() else {
                        return Err(invalid("missing TSR input"));
                    };
                    self.aa.temporal(
                        &mut b,
                        &mut frame,
                        reconstruction,
                        [receivers, ready(g)?, hdr, old_g],
                    )?;
                }
                Stage::VendorGuides => {
                    let Some(compose::Output::Color(hdr)) = composed.take() else {
                        return Err(invalid("missing vendor guide input"));
                    };
                    vendor_guides = Some(
                        self.aa.pack(
                            &mut b,
                            &mut frame,
                            [receivers, ready(g)?, hdr],
                            guides
                                .as_ref()
                                .filter(|_| guided_transmission)
                                .map(|t| [t.guides[0], t.guides[2]]),
                        )?,
                    );
                }
                Stage::VendorReconstruction => {
                    let packed = if let Some(compose::Output::Prepared(targets)) = composed.take() {
                        targets
                    } else {
                        vendor_guides.ok_or_else(|| invalid("missing packed vendor guides"))?
                    };
                    vendor_result = Some(self.aa.reconstruct(&mut b, reconstruction, packed)?);
                }
                Stage::VendorOutput => {
                    self.aa
                        .normalize(&mut b, &mut frame, ready(vendor_result)?)?;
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
