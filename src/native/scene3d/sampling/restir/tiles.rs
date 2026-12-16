//! Optional presampling for a large discrete endpoint distribution.
//! A screen block shares one proposal tile, never an evaluated target.
use super::super::{
    Address, Domain, Sampler, distribution::AliasTable, importance::Pmf, reuse::Reservoir,
};
use super::{Proposal, Result, invalid, pcg};

#[derive(Clone, Copy)]
struct EndpointDraw {
    key: u32,
    pmf: Pmf,
}
/// Immutable for one proposal distribution and frame. Rebuild if either
/// changes. All random draws here are separate from final path selection.
pub struct CandidateTiles {
    draws: Vec<EndpointDraw>,
    columns: u32,
    rng: Sampler,
}
impl CandidateTiles {
    /// The tile count and entries per tile must be powers of two. 128 by
    /// 1024 is a starting point for many emitters.
    /// # Errors
    /// Empty, non-dyadic or oversized pool.
    pub fn new(table: &AliasTable, rng: Sampler, tiles: u32, entries: u32) -> Result<Self> {
        let Some(n) = tiles.checked_mul(entries) else {
            return invalid("tile pool overflow");
        };
        if !tiles.is_power_of_two() || !entries.is_power_of_two() || n > 1 << 24 {
            return invalid("invalid proposal tile shape");
        }
        let mut draws = Vec::with_capacity(n as usize);
        for i in 0..n {
            let addr = Address::new([i / entries, i % entries], Domain::LightChoice).at(0, 1);
            let Some(x) = rng.sample_2d(addr, 0).and_then(|uv| table.sample(uv)) else {
                return invalid("invalid tiled proposal");
            };
            draws.push(EndpointDraw {
                key: x.value as u32,
                pmf: x.probability,
            });
        }
        Ok(Self {
            draws,
            columns: entries,
            rng,
        })
    }

    /// Resample without visibility. Evaluate visibility once on the selected
    /// endpoint when constructing the path. Zero proxy must imply zero true
    /// contribution. The returned effective PDF is the reciprocal RIS weight.
    /// Pass distinct stream indices for different draws and path depths.
    /// # Errors
    /// Invalid candidate count, proxy target, or nonrepresentable weight.
    pub fn select(
        &self,
        pixel: [u32; 2],
        stream: u32,
        count: u32,
        mut proxy: impl FnMut(u32) -> f32,
    ) -> Result<Proposal> {
        if !(1..=65536).contains(&count) {
            return invalid("invalid candidate count");
        }
        let block = pixel.map(|i| i / 8);
        let mask = self.draws.len() as u32 / self.columns - 1;
        let tile = pcg(pcg(self.rng.seed ^ self.rng.frame) ^ pcg(block[0]) ^ block[1]) & mask;
        let mut pool = Reservoir::default();
        for i in 0..count {
            let addr = Address::new(pixel, Domain::LightChoice).at(stream, 2 + i);
            let Some([u, v]) = self.rng.sample_2d(addr, 0) else {
                return invalid("invalid proposal address");
            };
            let col = (u * self.columns as f32) as u32;
            let x = self.draws[(tile * self.columns + col) as usize];
            pool.offer(x.key, proxy(x.key), x.pmf, v)?;
        }
        let Some(&key) = pool.sample() else {
            return Ok(Proposal::Terminated);
        };
        let pdf = pool.normalization().map_or(0., |w| w.recip() as f32);
        if !pdf.is_normal() || pdf <= 0. {
            return invalid("unrepresentable RIS weight");
        }
        Ok(Proposal::Draw { key, pdf })
    }
}
