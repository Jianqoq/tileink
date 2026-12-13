//! Probe rows follow the instance materials. No extra texture bindings are
//! needed by either the compressed or uncompressed surface programs.
use super::{MAX_MATERIALS, NativeError, Row, WIDTH, invalid};
use glam::Vec3;
/// Six 8×8 radiance faces followed by six cosine-convolved axis values.
/// Alpha is the fraction of captured geometry. Missing rays retain the sky.
pub const PROBE_TEXELS: usize = 390;
#[derive(Clone, Copy)]
pub struct ProbeGrid<'a> {
    pub min: Vec3,
    pub max: Vec3,
    pub side: u32,
    pub texels: &'a [[f32; 4]],
    pub diffuse: f32,
    pub reflections: f32,
}
impl ProbeGrid<'_> {
    #[must_use]
    pub fn valid(&self) -> bool {
        self.min.is_finite()
            && self.max.is_finite()
            && self.max.cmpgt(self.min).all()
            && (self.max - self.min).is_finite()
            && (2..=8).contains(&self.side)
            && self.texels.len() == (self.side as usize).pow(3) * PROBE_TEXELS
            && (0. ..=1.).contains(&self.diffuse)
            && (0. ..=1.).contains(&self.reflections)
            && self.texels.iter().all(|p| {
                p[..3].iter().all(|v| (0. ..=65504.).contains(v)) && (0. ..=1.).contains(&p[3])
            })
    }
    pub(super) fn append(self, table: &mut Vec<Row>) -> Result<(), NativeError> {
        if !self.valid() || table.len() + 4 * (self.side as usize).pow(3) > MAX_MATERIALS + 1 {
            return Err(invalid(
                "invalid probe volume or insufficient table capacity",
            ));
        }
        if self.diffuse == 0. && self.reflections == 0. {
            return Ok(());
        }
        table[0][88] = self.min.extend(table.len() as f32).to_array();
        table[0][89] = self.max.extend(self.side as f32).to_array();
        table[0][90] = [self.diffuse, self.reflections, 0., 0.];
        for probe in self.texels.as_chunks::<PROBE_TEXELS>().0 {
            for cols in probe.chunks(100) {
                let mut row = [[0.; 4]; WIDTH];
                row[..cols.len()].copy_from_slice(cols);
                table.push(row);
            }
        }
        Ok(())
    }
}
