//! `ReGIR` amortizes light candidate generation across nearby receivers.
//! Keep its world-space grid independent of camera history and rebuild
//! only when the light list, grid, frame or sampling seed changes.
use super::super::{Domain, resident};

use super::{Result, SamplingDevice, invalid, light::LightSet};
use crate::{NativeTexture, ShaderPipeline};

// Reserve separate address bits for indices even on frames whose low bits are set.
const CANDIDATE_BITS: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LightSelection {
    /// Draw from the NEE-AT proposal at each receiver.
    #[default]
    NeeAt,
    /// Reuse world-space RIS reservoirs inside the grid and traverse
    /// the light distribution for receivers outside it.
    ReGir(LightGrid),
    /// Nested world grids snapped to the current camera.
    ReGirClipmap(LightClipmap),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightGrid {
    /// Minimum corner in the same coordinate system as the query view.
    pub origin: [f32; 3],
    pub cell_size: f32,
    pub dimensions: [u32; 3],
    /// Independent reservoirs per cell.
    pub slots: u32,
    /// Candidate draws in each reservoir.
    pub candidates: u32,
}

impl Default for LightGrid {
    fn default() -> Self {
        Self {
            origin: [-8.; 3],
            cell_size: 1.,
            dimensions: [16; 3],
            slots: 8,
            candidates: 16,
        }
    }
}

/// Nested camera-relative grids. Only the finest covering level is sampled.
///
/// Newly exposed cells update immediately. Other cells refresh over
/// at most `refresh_period` frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightClipmap {
    pub cell_size: f32,
    pub dimensions: [u32; 3],
    pub levels: u32,
    pub slots: u32,
    pub candidates: u32,
    pub refresh_period: u32,
}
impl Default for LightClipmap {
    fn default() -> Self {
        Self {
            cell_size: 1.,
            dimensions: [16; 3],
            levels: 4,
            slots: 8,
            candidates: 16,
            refresh_period: 4,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GridPlan {
    grid: LightGrid,
    levels: u32,
    refresh: u32,
}
impl LightSelection {
    pub(super) fn plan(self, primary: &super::GpuVisibility) -> Result<Option<GridPlan>> {
        Ok(match self {
            Self::NeeAt => None,
            Self::ReGir(grid) => Some(GridPlan {
                grid,
                levels: 0,
                refresh: 1,
            }),
            Self::ReGirClipmap(c) => {
                if !(1..=12).contains(&c.levels) || !(1..=c.slots).contains(&c.refresh_period) {
                    return Err(invalid("invalid clipmap levels or refresh interval"));
                }
                let origin = primary.eye()?;
                if origin.iter().any(|v| (v / c.cell_size).abs() > 8e6) {
                    return Err(invalid(
                        "rebase the scene origin before sampling the clipmap",
                    ));
                }
                let grid = LightGrid {
                    origin,
                    cell_size: c.cell_size,
                    dimensions: c.dimensions,
                    slots: c.slots,
                    candidates: c.candidates,
                };
                Some(GridPlan {
                    grid,
                    levels: c.levels,
                    refresh: c.refresh_period,
                })
            }
        })
    }
}

impl GridPlan {
    fn extent(self, limit: u32) -> Result<[u32; 2]> {
        let [x, y, z] = self.grid.dimensions;
        let g = self.grid;
        let width = x.checked_mul(g.slots);
        let height = y
            .checked_mul(z)
            .and_then(|n| n.checked_mul(self.levels.max(1)));
        if !g.cell_size.is_normal()
            || g.cell_size <= 0.0
            || !(1..=1 << CANDIDATE_BITS).contains(&g.candidates)
            || width.is_none_or(|n| n == 0 || n > limit)
            || height.is_none_or(|n| n == 0 || n > limit)
            || g.slots > 65535
            || g.origin.iter().zip(g.dimensions).any(|(&o, d)| {
                !(o.abs() + g.cell_size * d as f32 * (1u32 << self.levels) as f32).is_finite()
            })
        {
            return Err(invalid(
                "invalid ReGIR grid, candidate count or texture extent",
            ));
        }
        Ok([x * g.slots, y * z * self.levels.max(1)])
    }
    pub(super) fn constants(self) -> [[u32; 4]; 2] {
        let [x, y, z] = self.grid.dimensions;
        let [a, b, c] = self.grid.origin.map(f32::to_bits);
        [
            [a, b, c, self.grid.cell_size.to_bits()],
            [x, y, z, self.grid.slots | (self.levels << 16)],
        ]
    }
}

pub(super) struct GridCache {
    size: [u32; 2],
    program: ShaderPipeline,
    image: NativeTexture,
    last: Option<(GridPlan, u32, u32)>,
}

impl GridCache {
    pub fn prepare(
        device: &SamplingDevice,
        lights: &LightSet,
        grid: GridPlan,
        seed: u32,
        frame: u32,
    ) -> Result<NativeTexture> {
        let cache = &mut *lights.grid.borrow_mut();
        let size = grid.extent(device.context.capabilities().max_texture_dimension)?;
        if cache.as_ref().is_none_or(|v| v.size != size) {
            let program = resident::build(
                size,
                &["emitters", "light_distribution"],
                &format!(
                    "{}\n{}\n{}",
                    super::light_distribution::ADDRESS,
                    include_str!("../../../../shaders/sampling/scene/nee_global.hlsli"),
                    super::super::shader::REUSE
                ),
                "",
                include_str!("../../../../shaders/sampling/scene/light_grid.hlsli"),
            )?;
            *cache = Some(Self {
                size,
                program,
                image: resident::texture(device, size)?,
                last: None,
            });
        }
        let entry = cache
            .as_mut()
            .ok_or_else(|| invalid("missing light grid"))?;
        let fresh = entry
            .last
            .as_ref()
            .is_some_and(|(g, s, f)| *g == grid && *s == seed && *f == frame);
        if !fresh {
            let mut cfg = resident::params(size);
            cfg[0][2] = lights.active;
            cfg[0][3] = frame;
            cfg[1] = [
                seed,
                grid.grid.candidates,
                lights.table_capacity(),
                CANDIDATE_BITS,
            ];
            cfg[4][0] = Domain::Reservoir as u32;
            cfg[2..4].copy_from_slice(&grid.constants());
            let mut batch = crate::NativeShaderBatch::new(&device.context);
            let mut partial = false;
            if let Some((old, s, f)) = &entry.last
                && grid.levels > 0
                && grid.refresh > 1
                && frame == f.wrapping_add(1)
                && seed == *s
            {
                let mut aligned = *old;
                aligned.grid.origin = grid.grid.origin;
                if aligned == grid {
                    cfg[5][..3].copy_from_slice(&old.grid.origin.map(f32::to_bits));
                    cfg[5][3] = grid.refresh;
                    partial = true;
                }
            }
            let args = [
                batch.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
                batch.import_texture(&lights.data)?,
                batch.import_texture(lights.light_table()?)?,
                if partial {
                    batch.import_texture(&entry.image)?
                } else {
                    batch.overwrite_texture(&entry.image)?
                },
            ];
            batch.record(&entry.program, &args)?;
            let _job = batch.submit()?;
            entry.last = Some((grid, seed, frame));
            lights.builds.set(lights.builds.get() + 1);
        }
        Ok(entry.image.clone())
    }
}
