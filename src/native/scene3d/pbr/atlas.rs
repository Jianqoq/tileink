//! Linear packing lets every slot choose its own UV transform, wrap and LOD.
//! One shared base level and distinct sRGB and data mip chains preserve the
//! interpretation of an image used for both color and surface attributes.
use super::{NativeContext, NativeError, NativeSubmission, NativeTexture, energy, invalid};
pub(super) struct Image {
    pub(super) base: [u32; 4],
    pub(super) mips: [u32; 4],
}
pub struct Atlas {
    pub(super) image: NativeTexture,
    pub(super) rects: Vec<Image>,
}
fn next([w, h]: [u32; 2]) -> [u32; 2] {
    [(w / 2).max(1), (h / 2).max(1)]
}
fn tail(mut size: [u32; 2]) -> u64 {
    let mut n = 0;
    while size != [1, 1] {
        size = next(size);
        n += u64::from(size[0]) * u64::from(size[1]);
    }
    n
}

struct Transfer {
    decode: [f32; 256],
    encode: Vec<u8>,
}
impl Transfer {
    fn new() -> Self {
        Self {
            decode: std::array::from_fn(|i| {
                let c = i as f32 / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            }),
            encode: (0..=65535)
                .map(|i| {
                    let x = i as f32 / 65535.;
                    let c = if x <= 0.003_130_8 {
                        x * 12.92
                    } else {
                        1.055 * x.powf(1. / 2.4) - 0.055
                    };
                    (c * 255.).round() as u8
                })
                .collect(),
        }
    }
}
// Exact box footprints include the last row and column in odd-sized levels.
fn reduce(src: &[u8], [w, h]: [u32; 2], srgb: Option<&Transfer>) -> Vec<u8> {
    let [nw, nh] = next([w, h]);
    let mut dst = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0.; 4];
            for j in y * h / nh..((y + 1) * h).div_ceil(nh) {
                let wy = ((j + 1) * nh).min((y + 1) * h) - (j * nh).max(y * h);
                for i in x * w / nw..((x + 1) * w).div_ceil(nw) {
                    let wx = ((i + 1) * nw).min((x + 1) * w) - (i * nw).max(x * w);
                    let weight = (wx * wy) as f32 / (w * h) as f32;
                    let start = ((j * w + i) * 4) as usize;
                    for (k, v) in sum.iter_mut().enumerate() {
                        let b = src[start + k];
                        let value = match srgb {
                            Some(t) if k < 3 => t.decode[usize::from(b)],
                            _ => f32::from(b) / 255.,
                        };
                        *v += weight * value;
                    }
                }
            }
            for (k, x) in sum.into_iter().enumerate() {
                dst.push(match srgb {
                    Some(t) if k < 3 => t.encode[(x.clamp(0., 1.) * 65535.).round() as usize],
                    _ => (x * 255.).round() as u8,
                });
            }
        }
    }
    dst
}

impl Atlas {
    /// Upload straight RGBA8 pixels and filtered mipmaps, once per asset.
    /// # Errors
    /// Rejects invalid dimensions, incorrect byte counts or an oversized atlas.
    pub fn upload<'a>(
        ctx: &NativeContext,
        images: impl IntoIterator<Item = ([u32; 2], &'a [u8])>,
    ) -> Result<(Self, NativeSubmission), NativeError> {
        let images = images.into_iter().collect::<Vec<_>>();
        let mut pixels = energy::TEXELS;
        for &(size, bytes) in &images {
            let [w, h] = size;
            if size.contains(&0) || w > 16384 || h > 16384 || bytes.len() != (w * h * 4) as usize {
                return Err(invalid("invalid surface image extent or byte count"));
            }
            pixels += u64::from(w) * u64::from(h) + 2 * tail(size);
            if pixels > 16384 * 16384 {
                return Err(invalid("surface atlas exceeds 16384 squared texels"));
            }
        }
        let width = pixels.min(16384) as u32;
        let height = (pixels as u32).div_ceil(width);
        let capacity = (width * height * 4) as usize;
        let mut data = Vec::with_capacity(capacity);
        data.extend_from_slice(energy::table());
        let mut rects = Vec::with_capacity(images.len());
        let origin = |size: usize| {
            let i = (size / 4) as u32;
            [i % width, i / width]
        };
        let transfer = std::sync::LazyLock::new(Transfer::new);
        for ([w, h], bytes) in images {
            let [x, y] = origin(data.len());
            data.extend_from_slice(bytes);
            let mut mips = [0; 4];
            for mode in 0..2 {
                mips[mode * 2..mode * 2 + 2].copy_from_slice(&origin(data.len()));
                let mut size = [w, h];
                let mut start = data.len() - bytes.len();
                let mut first = true;
                while size != [1, 1] {
                    let src = if first { bytes } else { &data[start..] };
                    let level = reduce(src, size, (mode == 1).then(|| &*transfer));
                    start = data.len();
                    data.extend_from_slice(&level);
                    size = next(size);
                    first = false;
                }
            }
            rects.push(Image {
                base: [x, y, w, h],
                mips,
            });
        }
        data.resize(capacity, 0);
        let image = ctx.create_texture(width, height)?;
        let receipt = image.upload_rgba8(data)?;
        Ok((Self { image, rects }, receipt))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mip_filter_handles_odd_edges_and_decodes_color_only() {
        let data = [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        assert_eq!(reduce(&data, [3, 1], None), [85; 4]);
        assert_eq!(
            reduce(&data, [3, 1], Some(&Transfer::new())),
            [156, 156, 156, 85]
        );
        assert_eq!(tail([7, 3]), 4);
    }
}
