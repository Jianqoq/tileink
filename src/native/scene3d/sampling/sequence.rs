//! Padded 2D Sobol nets and addressed stochastic samples. Unsigned
//! wraparound is part of each permutation, including in debug builds.
use super::{Address, Sampler, Sequence};

pub(super) const MASK: &[u8; 32 * 32 * 32 * 3] =
    include_bytes!("../../../shaders/sampling/stbn.bin");

// PCG RXS-M-XS, one permutation of a 32-bit counter.
pub(super) const fn pcg(key: u32) -> u32 {
    let state = key.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let bits = ((state >> (4 + (state >> 28))) ^ state).wrapping_mul(277_803_737);
    bits ^ (bits >> 22)
}

// Fast hash-based Owen scrambling (Burley). Lower input bits determine
// higher output bits, so reverse the word around this nested permutation.
const fn scramble(x: u32, key: u32) -> u32 {
    let mut v = x.reverse_bits().wrapping_add(key);
    v ^= v.wrapping_mul(0x6c50_b47c);
    v ^= v.wrapping_mul(0xb82f_1e52);
    v ^= v.wrapping_mul(0xc7af_e638);
    v ^= v.wrapping_mul(0x8d22_f6e6);
    v.reverse_bits()
}

// Pascal matrix over GF(2), applied to a bit-reversed index.
pub(super) fn pascal(mut v: u32) -> u32 {
    for (bits, mask) in [
        (1, 0xaaaa_aaaa),
        (2, 0xcccc_cccc),
        (4, 0xf0f0_f0f0),
        (8, 0xff00_ff00),
        (16, 0xffff_0000),
    ] {
        v ^= (v << bits) & mask;
    }
    v
}

// Third Sobol generator, primitive polynomial x^2+x+1 with m=(1,3).
const fn directions() -> [u32; 32] {
    let mut d = [0; 32];
    d[0] = 1 << 31;
    d[1] = 3 << 30;
    let mut n = 2;
    while n < 32 {
        d[n] = d[n - 1] ^ d[n - 2] ^ (d[n - 2] >> 2);
        n += 1;
    }
    d
}

const fn sobol_z(mut index: u32) -> u32 {
    const C: [u32; 32] = directions();
    let mut v = 0;
    while index != 0 {
        v ^= C[index.trailing_zeros() as usize];
        index &= index - 1;
    }
    v
}

const fn spread(mut v: u32) -> u32 {
    v &= 65535;
    v = (v | (v << 8)) & 0x00ff_00ff;
    v = (v | (v << 4)) & 0x0f0f_0f0f;
    v = (v | (v << 2)) & 0x3333_3333;
    (v | (v << 1)) & 0x5555_5555
}

// O2m3 finite-row generators (Ahmed, Pharr & Huang 2026, eq. 16).
// The input and the output are ordered MSB first.
fn o2m3(v: u32) -> [u32; 3] {
    let off = ((v >> 1) & 0x4514_5145) ^ ((v << 1) & 0x8a28_a28a);
    [v, off ^ (v & 0xb5eb_5eb5), off ^ (v & 0x7ad7_ad7a)].map(|bits| {
        let mut x = bits ^ ((bits << 2) & 0xf3cf_3cf3) ^ ((bits << 3) & 0x4104_1041);
        for (shift, mask) in [(4, 0x3f03_f03f), (8, 0x0fff_000f), (16, 0x00ff_ffff)] {
            x ^= (x << shift) & mask;
        }
        x
    })
}

fn unit(word: u32) -> f32 {
    (word >> 8) as f32 * (1. / 16_777_216.)
}

pub(super) fn sobol_pair(v: u32) -> [f32; 2] {
    [unit(v), unit(pascal(v))]
}

pub(super) const fn address_key(
    seed: u32,
    domain: super::Domain,
    bounce: u32,
    dimension: u32,
) -> u32 {
    pcg(pcg(pcg(pcg(seed) ^ domain as u32) ^ bounce) ^ dimension)
}

impl Sampler {
    fn words(self, addr: Address, sample: u32, triple: bool) -> Option<[u32; 3]> {
        let ix = self.index(sample)?;
        let n = ix as u32;
        let [x, y] = addr.pixel;
        let epoch = (ix >> 32) as u32;
        let key = address_key(self.seed ^ epoch, addr.domain, addr.bounce, addr.dimension);
        let point = pcg(pcg(key ^ x) ^ y);
        // Unused lanes in an adaptive block must not permanently exclude
        // the same leading strata. XOR permutes aligned dyadic sub-blocks
        // without changing the full net or crossing a frame boundary.
        let shift = || pcg(key ^ self.frame) & ((1u32 << self.bits) - 1);
        let offsets = [0, 0x9e37_79b9, 0x3c6e_f372];
        Some(match self.sequence(addr.domain) {
            Sequence::Pcg => offsets.map(|salt| pcg(n ^ pcg(point ^ salt))),
            Sequence::OwenSobol => {
                let n = n ^ shift();
                let v = n.reverse_bits();
                let raw = [v, pascal(v), if triple { sobol_z(n) } else { 0 }];
                std::array::from_fn(|i| scramble(raw[i], pcg(point ^ offsets[i])))
            }
            Sequence::Stbn => {
                // Preserve the mask's temporal line within a cycle. Give each
                // sample, spatial tile and cycle its own toroidal translation.
                let shift =
                    pcg(pcg(pcg(pcg(key ^ (x >> 5)) ^ (y >> 5)) ^ sample) ^ (self.frame >> 5));
                let k = ((x.wrapping_add(shift) & 31)
                    | ((y.wrapping_add(shift >> 5) & 31) << 5)
                    | ((self.frame.wrapping_add(shift >> 10) & 31) << 10))
                    as usize;
                std::array::from_fn(|i| {
                    (u32::from(MASK[3 * k + i]) << 24) | (pcg(n ^ pcg(point ^ offsets[i])) >> 8)
                })
            }
            Sequence::ZPlusPlus => {
                let tile = 16 - self.bits.div_ceil(2);
                let local = pcg(pcg(key ^ (x >> tile)) ^ (y >> tile));
                // A nested permutation of the Morton index, then the STZ
                // pixel and frame interlacings (Z++ equations 3, 5 and 6).
                let z = scramble(spread(x) | (spread(y) << 1), local);
                let temporal = self.frame ^ ((self.frame & 0xaaaa_aaaa) << 1);
                let start = (z ^ (z << 2) ^ temporal) << self.bits;
                let v = (start | (sample ^ shift())).reverse_bits();
                let raw = if triple { o2m3(v) } else { [v, pascal(v), 0] };
                std::array::from_fn(|i| scramble(raw[i], pcg(local ^ offsets[i])))
            }
        })
    }

    /// Retain low bits for integer partitions and sliced distributions.
    #[must_use]
    pub fn sample_bits(self, addr: Address, sample: u32) -> Option<u32> {
        Some(self.words(addr, sample, false)?[0])
    }
    /// First coordinate of the same draw as `sample_2d`. Out-of-block access
    /// returns None rather than aliasing a future frame.
    #[must_use]
    pub fn sample_1d(self, addr: Address, sample: u32) -> Option<f32> {
        self.sample_bits(addr, sample).map(unit)
    }
    #[must_use]
    pub fn sample_2d(self, addr: Address, sample: u32) -> Option<[f32; 2]> {
        let [x, y, _] = self.words(addr, sample, false)?;
        Some([unit(x), unit(y)])
    }
    /// One joint 3D draw. Z++ uses the base-4 net, not a 2D draw plus a scalar.
    #[must_use]
    pub fn sample_3d(self, addr: Address, sample: u32) -> Option<[f32; 3]> {
        Some(self.words(addr, sample, true)?.map(unit))
    }
}

#[test]
fn pascal_generator_and_interlace_are_not_gray_ordered() {
    assert_eq!(sobol_pair(1 << 30), [0.25, 0.75]);
    assert_eq!(sobol_pair(3 << 30), [0.75, 0.25]);
    assert_eq!(sobol_pair(1 << 29), [0.125, 0.625]);
    let order: Vec<_> = (0u32..8).map(|n| n ^ ((n & 0xaaaa_aaaa) << 1)).collect();
    assert_eq!(order, [0, 1, 6, 7, 4, 5, 2, 3]);
}
