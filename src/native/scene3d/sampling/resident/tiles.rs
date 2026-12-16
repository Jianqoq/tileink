use super::{
    GpuDistribution, NativeSubmission, NativeTexture, Result, SamplingDevice, ShaderPipeline,
    Table, build, invalid, params, step, texture,
};

/// Per-frame proposal bank. XY contains a split 32-bit key or a continuous
/// UV, Z the sampling probability or area density, W the validity flag.
pub struct GpuTiles {
    device: SamplingDevice,
    kernel: ShaderPipeline,
    image: NativeTexture,
    ready: bool,
}
impl GpuTiles {
    /// # Errors
    /// Tile count and width must be powers of two supported by the device.
    pub fn new(d: &SamplingDevice, tiles: u32, entries: u32) -> Result<Self> {
        if !tiles.is_power_of_two()
            || !entries.is_power_of_two()
            || tiles.checked_mul(entries).is_none_or(|v| v > 1 << 24)
        {
            return Err(invalid("invalid tile pool"));
        }
        let size = [entries, tiles];
        let image = texture(d, size)?;
        let kernel = build(
            size,
            &["table_data", "validity"],
            "",
            "",
            include_str!("../../../../shaders/sampling/presample.hlsli"),
        )?;
        Ok(Self {
            device: d.clone(),
            kernel,
            image,
            ready: false,
        })
    }
    /// # Errors
    /// Missing source table or device failure.
    pub fn generate(
        &mut self,
        table: &GpuDistribution,
        seed: u32,
        frame: u32,
    ) -> Result<NativeSubmission> {
        let tex = table.output().ok_or_else(|| invalid("table not built"))?;
        let validity = table
            .validity()
            .ok_or_else(|| invalid("unverified sampling table"))?;
        let mut cfg = params(self.image.size().into());
        let (mode, depth) = match table.kind() {
            Table::Alias => (2, 0),
            Table::Cdf | Table::Grid => (1, 0),
            Table::Slices(n) => (3, n),
        };
        let [w, h] = table.size();
        cfg[0][3] = frame;
        cfg[1] = [seed, mode, w, h];
        cfg[4] = [depth, tex.size().0, 0, 0];
        let job = step(
            &self.device,
            &self.kernel,
            &cfg,
            &[tex, validity],
            &self.image,
        )?;
        self.ready = true;
        Ok(job)
    }
    #[must_use]
    pub fn output(&self) -> Option<&NativeTexture> {
        self.ready.then_some(&self.image)
    }
}
