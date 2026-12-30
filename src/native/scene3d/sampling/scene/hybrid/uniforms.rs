//! The first twelve rows also serve the renderer's shared material footprint API.
//! Keep src/shaders/hybrid/frame/uniforms.hlsli in sync.
use super::super::{GpuVisibility, light::LightSet, material::Evaluation};
use super::{
    Denoiser, GpuEnvironment, LightKind, NrdDiffuse, Result,
    frame::{Input, KeySource},
    probes::Grid,
};

pub(super) struct Uniforms {
    pub raw: Vec<[u32; 4]>,
    pub settings: [[u32; 4]; 8],
    pub single_sky: bool,
    pub secondary_sampled: bool,
}
fn floats(row: [f32; 4]) -> [u32; 4] {
    row.map(f32::to_bits)
}

impl Input<'_> {
    // A bounded set of delta lights is evaluated directly. The sample
    // distribution for the remaining emitters is conditioned on this prefix.
    pub fn isolated(&self) -> u32 {
        let delta = self
            .lights
            .source
            .iter()
            .filter(|s| s.emission != [0.; 3])
            .take_while(|s| s.radius == 0. && !matches!(s.kind, LightKind::Rectangle { .. }))
            .count() as u32;
        if delta <= self.settings.direct.candidates {
            delta
        } else {
            0
        }
    }
    pub fn uniforms(
        &self,
        hits: &GpuVisibility,
        palette: &Evaluation,
        set: &LightSet,
        grid: Grid,
        filters: [Denoiser; 3],
        sky_fraction: f32,
    ) -> Result<Uniforms> {
        let size = hits.extent().1;
        let mut settings = self.lights.lighting_params(size);
        let cfg = self.settings;
        let key = self.key;
        let dd = cfg.direct;
        let sky: Option<&GpuEnvironment> = self.lights.extra.environment.as_ref();
        let single_sky = sky.is_some_and(|sky| sky.extent[..2] == [1, 1]);
        let prefix = self.isolated();
        settings[0] = [size[0], size[1], set.active, self.index];
        settings[1] = [
            cfg.seed,
            prefix,
            u32::from(self.previous.is_some()),
            cfg.view as u32,
        ];
        settings[4] = [0, 0, 255, set.table_capacity()];
        settings[5][1] = sky_fraction.to_bits();
        let mut raw = vec![[0; 4]; super::filters::TABLE_START];
        raw[0] = [
            dd.candidates,
            dd.history,
            dd.neighbors,
            dd.spatial_radius.to_bits(),
        ];
        let occ = cfg.occlusion;
        raw[1] = floats([occ.radius, occ.contact, occ.thickness, self.view.far]);
        raw[2] = floats(hits.ray_origin()?);
        if let Some(sun) = key {
            raw[3] = floats(sun.toward.extend(sun.radius).to_array());
            raw[4] = floats(
                sun.irradiance
                    .extend(if sun.source == KeySource::Daylight {
                        2.
                    } else {
                        1.
                    })
                    .to_array(),
            );
        }
        let [jx, jy] = self.jitter;
        let [px, py] = self.previous.map_or(self.jitter, |h| h.jitter);
        raw[5] = floats([jx, jy, px, py]);
        raw[6] = hits.cone()?;
        raw[6][2] = u32::from(self.stationary_eye);
        raw[7..12].copy_from_slice(&hits.ray_frame()?);
        let previous = self.previous.map_or(self.vp, |h| h.vp);
        raw[12..16].copy_from_slice(&self.vp.transpose().to_cols_array_2d().map(floats));
        raw[16..20].copy_from_slice(&previous.transpose().to_cols_array_2d().map(floats));
        raw[20] = floats(self.view.camera.transpose().z_axis.to_array());
        if let Some(r) = cfg.reflections {
            raw[21] = floats([r.thickness, r.max_roughness, r.min_rate, self.view.near]);
            raw[22] = [
                r.screen_steps,
                r.transmission_layers,
                r.max_optical_bounces.map_or(0, std::num::NonZeroU32::get),
                1 | (u32::from(
                    filters[1] == Denoiser::Nrd
                        && cfg.view == super::ViewMode::Beauty
                        && cfg.indirect.levels > 0,
                ) << 1),
            ];
        }
        let gi = cfg.indirect;
        let mut pitch = 0.;
        if gi.levels != 0 {
            // Surface area in screenspace scales quadratically. Leave room
            // for depth discontinuities and the overlap between LODs.
            let footprint = (2. * (size[0] as f32) * (size[1] as f32) / (gi.capacity as f32))
                .max(2. * gi.directions as f32)
                .sqrt();
            pitch = f32::from_bits(raw[6][0]) * footprint;
        }
        raw[23] = floats([gi.spacing, pitch, 1.6, 0.9]);
        raw[24..30].copy_from_slice(&grid.levels);
        raw[30] = grid.extent;
        raw[31] = grid.tile;
        let f = cfg.filters;
        raw[super::filters::FILTER_START..39].copy_from_slice(&f.rows());
        let [direct, glossy] = f.support_radii();
        raw[41][1..3].copy_from_slice(&[direct.to_bits(), glossy.to_bits()]);
        raw[39] = [
            u32::from(filters[0] == Denoiser::Spatial),
            u32::from(filters[1] == Denoiser::Spatial),
            match filters[2] {
                Denoiser::Off => 0,
                Denoiser::Spatial => 1,
                Denoiser::Nrd => match cfg.diffuse_filter {
                    NrdDiffuse::Relax => 2,
                    NrdDiffuse::Reblur => 3,
                },
            },
            f.shadow.min_radius.to_bits(),
        ];
        raw[40] = [
            set.active,
            prefix,
            set.keys.analytic,
            u32::from(sky.is_some()),
        ];
        raw[42] = [
            self.output_size[0],
            self.output_size[1],
            self.view.near.to_bits(),
            u32::from(single_sky),
        ];
        if let Some(shader) = &palette.program {
            raw[41][0] = shader.table.borrow().len() as u32;
            raw[43..51].copy_from_slice(&shader.parameters().map(floats));
            raw.extend_from_slice(&shader.table.borrow());
        }
        // H25. Reverse lookup for BSDF hits follows the variable material
        // table. The mask page count excludes the range records at its tail.
        if set.mesh_pages != 0 && (cfg.reflections.is_some() || gi.levels != 0) {
            raw[41][3] = set.mesh_pages;
            raw.extend_from_slice(&set.mesh_ranges);
        }
        Ok(Uniforms {
            raw,
            settings,
            single_sky,
            secondary_sampled: set.active > prefix,
        })
    }
}
