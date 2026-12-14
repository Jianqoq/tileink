//! Probe rows follow the instance materials. No extra texture bindings are
//! needed by either the compressed or uncompressed surface programs.
use super::{MAX_MATERIALS, NativeError, Row, WIDTH, invalid};
use glam::Vec3;
/// Six 8×8 radiance faces followed by six cosine-convolved axis values.
/// Alpha is the fraction of captured geometry. Missing rays retain the sky.
pub const PROBE_TEXELS: usize = 390;
pub(super) const DYNAMIC_TEXELS: usize = PROBE_TEXELS + 6;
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
    fn stride(&self) -> usize {
        if (2..=8).contains(&self.side)
            && self.texels.len() == (self.side as usize).pow(3) * DYNAMIC_TEXELS
        {
            DYNAMIC_TEXELS
        } else {
            PROBE_TEXELS
        }
    }
    #[must_use]
    pub fn valid(&self) -> bool {
        self.min.is_finite()
            && self.max.is_finite()
            && self.max.cmpgt(self.min).all()
            && (self.max - self.min).is_finite()
            && (2..=8).contains(&self.side)
            && self.texels.len() == (self.side as usize).pow(3) * self.stride()
            && (0. ..=1.).contains(&self.diffuse)
            && (0. ..=1.).contains(&self.reflections)
            && self.texels.iter().all(|p| {
                p[..3].iter().all(|v| (0. ..=65504.).contains(v)) && (0. ..=1.).contains(&p[3])
            })
    }
    /// Header and probe rows share the material table. Disabled lighting
    /// reserves no storage, including when an editor retains a previous bake.
    #[must_use]
    pub fn material_capacity(&self) -> usize {
        if self.diffuse == 0. && self.reflections == 0. {
            return MAX_MATERIALS;
        }
        MAX_MATERIALS.saturating_sub(
            (self.side as usize)
                .saturating_pow(3)
                .saturating_mul(PROBE_TEXELS.div_ceil(100)),
        )
    }
    pub(super) fn append(self, table: &mut Vec<Row>) -> Result<(), NativeError> {
        if !self.valid() || table.len() > self.material_capacity() + 1 {
            return Err(invalid(
                "invalid probe volume or insufficient table capacity",
            ));
        }
        if self.diffuse == 0. && self.reflections == 0. {
            return Ok(());
        }
        table[0][88] = self.min.extend(table.len() as f32).to_array();
        table[0][89] = self.max.extend(self.side as f32).to_array();
        let dynamic = self.stride() == DYNAMIC_TEXELS;
        table[0][90] = [
            self.diffuse,
            self.reflections,
            if dynamic { 1. } else { 0. },
            0.,
        ];
        for probe in self.texels.chunks_exact(self.stride()) {
            for cols in probe.chunks(100) {
                let mut row = [[0.; 4]; WIDTH];
                row[..cols.len()].copy_from_slice(cols);
                table.push(row);
            }
        }
        Ok(())
    }
}

#[test]
fn disabled_probes_cost_no_rows_and_enabled_grids_fit_exactly() {
    let data = vec![[0.; 4]; 8 * PROBE_TEXELS];
    let mut p = ProbeGrid {
        min: Vec3::ZERO,
        max: Vec3::ONE,
        side: 2,
        texels: &data,
        diffuse: 0.,
        reflections: 0.,
    };
    let mut rows = vec![[[0.; 4]; WIDTH]; MAX_MATERIALS + 1];
    p.append(&mut rows).unwrap();
    assert_eq!(rows.len(), MAX_MATERIALS + 1);
    p.diffuse = 1.;
    rows.truncate(MAX_MATERIALS + 2 - 32);
    assert!(p.append(&mut rows).is_err());
    rows.pop();
    p.append(&mut rows).unwrap();
    assert_eq!(rows.len(), MAX_MATERIALS + 1);
}
