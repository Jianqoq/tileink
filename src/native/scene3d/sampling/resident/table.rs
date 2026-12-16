use super::{
    NativeShaderBatch, NativeSubmission, NativeTexture, Result, SamplingDevice, ShaderPipeline,
    build, invalid, params, texture,
};

/// Choose one build algorithm per input distribution. Constant maps can
/// keep the CPU tables. Changing maps require no host readback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Cdf,
    Grid,
    /// Walker alias construction in one shared-memory group (up to 1024 entries).
    Alias,
    /// Equal mass subdivision of a summed area table, up to 16 levels.
    Slices(u32),
}

pub struct GpuDistribution {
    device: SamplingDevice,
    size: [u32; 2],
    kind: Table,
    prefix: Option<ShaderPipeline>,
    grid: Option<GridScan>,
    scratch: Vec<NativeTexture>,
    finish: ShaderPipeline,
    table: NativeTexture,
    ready: bool,
    checks: Vec<(ShaderPipeline, NativeTexture)>,
}

// A conditional grid only consumes the last column of the vertical scan.
// Retain the horizontal prefixes and scan that column in two narrow images.
struct GridScan {
    masked: ShaderPipeline,
    vertical: ShaderPipeline,
    columns: [NativeTexture; 2],
}

impl GpuDistribution {
    /// # Errors
    /// Rejects invalid dimensions or unsupported allocation sizes.
    pub fn new(d: &SamplingDevice, size: [u32; 2], kind: Table) -> Result<Self> {
        let [w, h] = size;
        if size.contains(&0) || w.checked_mul(h).is_none_or(|n| n > 1 << 24) {
            return Err(invalid("invalid sampling map"));
        }
        let (extent, mode) = match kind {
            Table::Cdf if h == 1 => (size, 0),
            Table::Grid => (size, 1),
            Table::Alias if h == 1 && w <= 1024 => (size, 2),
            Table::Slices(depth) if depth <= 16 => {
                ([1 << depth.min(8), 1 << depth.saturating_sub(8)], 3)
            }
            _ => return Err(invalid("unsupported sampling table extent")),
        };
        let mut scratch = Vec::new();
        let prefix = if mode == 2 {
            None
        } else {
            for _ in 0..2 {
                scratch.push(texture(d, size)?);
            }
            Some(build(
                size,
                &["weights"],
                "",
                "",
                include_str!("../../../../shaders/sampling/prefix.hlsli"),
            )?)
        };
        let grid = if kind == Table::Grid {
            let column = [h, 1];
            Some(GridScan {
                masked: build(
                    size,
                    &["weights", "changed_rows"],
                    "#define TI_DIRTY_ROWS 1\n",
                    "",
                    include_str!("../../../../shaders/sampling/prefix.hlsli"),
                )?,
                vertical: build(
                    column,
                    &["weights"],
                    "",
                    "",
                    include_str!("../../../../shaders/sampling/column.hlsli"),
                )?,
                columns: [texture(d, column)?, texture(d, column)?],
            })
        } else {
            None
        };
        let (dispatch, shared) = if mode == 2 {
            (
                [1, 1],
                "float bins[1024];\nuint links[1024];\nuint ids[1024];",
            )
        } else {
            (extent, "")
        };
        let extra = format!(
            "#define TI_MODE {mode}\n{}",
            include_str!("../../../../shaders/sampling/tables.hlsli")
        );
        let finish = build(
            dispatch,
            if grid.is_some() {
                &["weights", "marginal"]
            } else {
                &["weights"]
            },
            &extra,
            shared,
            include_str!("../../../../shaders/sampling/build.hlsli"),
        )?;
        // A collapsed interval will never be selected by binary search.
        // Validate the entire distribution before exposing candidate draws.
        let mut checks = Vec::new();
        let mut count = extent[0] * extent[1];
        loop {
            count = count.div_ceil(4096);
            let check = build(
                [count * 8, 1],
                &["table_data"],
                "",
                "uint flags[64];",
                include_str!("../../../../shaders/sampling/validate.hlsli"),
            )?;
            checks.push((check, texture(d, [count, 1])?));
            if count == 1 {
                break;
            }
        }
        Ok(Self {
            checks,
            grid,
            device: d.clone(),
            size,
            kind,
            prefix,
            scratch,
            finish,
            table: texture(d, extent)?,
            ready: false,
        })
    }
    #[must_use]
    pub const fn kind(&self) -> Table {
        self.kind
    }
    #[must_use]
    pub const fn size(&self) -> [u32; 2] {
        self.size
    }
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.ready.then_some(&self.table)
    }
    /// Single texel with positive W only when every entry is valid. GPU
    /// consumers of raw tables must test this. Candidate banks do so automatically.
    #[must_use]
    pub fn validity(&self) -> Option<&NativeTexture> {
        self.output()?;
        self.checks.last().map(|(_, tex)| tex)
    }
    /// The red channel contains nonnegative weights. Empty or invalid
    /// distributions emit a negative status in W. Sample only valid tables.
    /// # Errors
    /// Texture mismatch or device failure.
    pub fn update(&mut self, image: &NativeTexture) -> Result<NativeSubmission> {
        self.refresh(image, None)
    }
    /// Rebuild only flagged horizontal prefixes of an initialized Grid.
    /// A GPU mask of size [1,height] uses nonzero X for a changed row.
    /// All probabilities and validity flags are renormalized on the device.
    /// # Errors
    /// Wrong kind, missing full update, invalid texture or device failure.
    pub fn update_rows(
        &mut self,
        image: &NativeTexture,
        changed: &NativeTexture,
    ) -> Result<NativeSubmission> {
        if self.grid.is_none() || !self.ready || changed.size() != (1, self.size[1]) {
            return Err(invalid("expected an initialized grid and a per-row mask"));
        }
        self.refresh(image, Some(changed))
    }
    fn refresh(
        &mut self,
        image: &NativeTexture,
        changed: Option<&NativeTexture>,
    ) -> Result<NativeSubmission> {
        if image.size() != self.size.into() {
            return Err(invalid("distribution image size"));
        }
        let mut b = NativeShaderBatch::new(&self.device.context);
        let mut src = b.import_texture(image)?;
        let mut data = params(self.size);
        let mask = changed.map(|m| b.import_texture(m)).transpose()?;
        if let Some(k) = &self.prefix {
            let mut access = |t| {
                if mask.is_some() {
                    b.import_texture(t)
                } else {
                    b.overwrite_texture(t)
                }
            };
            let targets = [access(&self.scratch[0])?, access(&self.scratch[1])?];
            let mut pass = 0;
            for axis in 0..if self.grid.is_some() { 1 } else { 2 } {
                let mut stride = u32::from(axis != 0);
                while stride < self.size[axis] {
                    data[1] = [stride, axis as u32, 0, 0];
                    let cfg = b.buffer(bytemuck::bytes_of(&data).to_vec())?;
                    let dst = targets[pass % 2];
                    if let (Some(mask), Some(g)) = (mask, &self.grid) {
                        b.record(&g.masked, &[cfg, src, mask, dst])?;
                    } else {
                        b.record(k, &[cfg, src, dst])?;
                    }
                    src = dst;
                    pass += 1;
                    stride = (2 * stride).max(1);
                }
            }
        }
        let depth = if let Table::Slices(d) = self.kind {
            d
        } else {
            0
        };
        data[1] = [self.table.size().0, self.table.size().1, depth, 0];
        let cfg = b.buffer(bytemuck::bytes_of(&data).to_vec())?;
        let dst = b.overwrite_texture(&self.table)?;
        if let Some(grid) = &self.grid {
            let columns = [
                b.overwrite_texture(&grid.columns[0])?,
                b.overwrite_texture(&grid.columns[1])?,
            ];
            let mut input = src;
            let mut stride = 0;
            let mut index = 0;
            while stride < self.size[1] {
                data[1] = [stride, 0, 0, 0];
                let scan = b.buffer(bytemuck::bytes_of(&data).to_vec())?;
                b.record(&grid.vertical, &[scan, input, columns[index]])?;
                input = columns[index];
                index ^= 1;
                stride = (2 * stride).max(1);
            }
            b.record(&self.finish, &[cfg, src, input, dst])?;
        } else {
            b.record(&self.finish, &[cfg, src, dst])?;
        }
        let mut prev = dst;
        let mut extent = self.table.size();
        for (kernel, out) in &self.checks {
            let next = b.overwrite_texture(out)?;
            let config = b.buffer(bytemuck::bytes_of(&params(extent.into())).to_vec())?;
            b.record(kernel, &[config, prev, next])?;
            extent = out.size();
            prev = next;
        }
        let job = b.submit()?;
        self.ready = true;
        Ok(job)
    }
}
