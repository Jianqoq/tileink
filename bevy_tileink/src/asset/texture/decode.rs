//! CPU fallback used only for explicit reads or devices without a compatible
//! native format. RGBA8 preview clamps HDR and negative signed channels.
use super::{F, Result};
use texture2ddecoder as decoder;

pub(super) fn rgba(f: F, data: &[u8], [w, h]: [u32; 2]) -> Result<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    if matches!(f, F::Bc4Signed | F::Bc5Signed) {
        return Ok(signed(data, w, h, f.bytes()));
    }
    let mut dst = vec![0u32; w * h];
    let [x, y] = f.footprint();
    match f {
        F::Bc1Rgb => decoder::decode_bc1(data, w, h, &mut dst),
        F::Bc1Rgba => decoder::decode_bc1a(data, w, h, &mut dst),
        F::Bc2 => decoder::decode_bc2(data, w, h, &mut dst),
        F::Bc3 => decoder::decode_bc3(data, w, h, &mut dst),
        F::Bc4 => decoder::decode_bc4(data, w, h, &mut dst),
        F::Bc5 => decoder::decode_bc5(data, w, h, &mut dst),
        F::Bc6h => decoder::decode_bc6_unsigned(data, w, h, &mut dst),
        F::Bc6hSigned => decoder::decode_bc6_signed(data, w, h, &mut dst),
        F::Bc7 => decoder::decode_bc7(data, w, h, &mut dst),
        F::Etc2Rgb => decoder::decode_etc2_rgb(data, w, h, &mut dst),
        F::Etc2RgbA1 => decoder::decode_etc2_rgba1(data, w, h, &mut dst),
        F::Etc2Rgba => decoder::decode_etc2_rgba8(data, w, h, &mut dst),
        F::EacR => decoder::decode_eacr(data, w, h, &mut dst),
        F::EacRg => decoder::decode_eacrg(data, w, h, &mut dst),
        F::EacRSigned => decoder::decode_eacr_signed(data, w, h, &mut dst),
        F::EacRgSigned => decoder::decode_eacrg_signed(data, w, h, &mut dst),
        _ => decoder::decode_astc(data, w, h, x as usize, y as usize, &mut dst),
    }
    .map_err(|e| anyhow::anyhow!(e))?;
    let mut out = Vec::with_capacity(w * h * 4);
    for word in dst {
        let [b, mut g, mut r, a] = word.to_le_bytes();
        if matches!(f, F::EacRSigned | F::EacRgSigned) {
            let positive = |v: u8| (u16::from(v) * 2).saturating_sub(255) as u8;
            r = positive(r);
            g = positive(g);
        }
        let opaque = matches!(
            f,
            F::Bc1Rgb
                | F::Bc4
                | F::Bc5
                | F::Bc6h
                | F::Bc6hSigned
                | F::EacR
                | F::EacRg
                | F::EacRSigned
                | F::EacRgSigned
        );
        out.extend_from_slice(&[r, g, b, if opaque { 255 } else { a }]);
    }
    Ok(out)
}

// Signed BC4/5 interpolate signed endpoints before conversion. Decoding
// unsigned first would select a different palette for endpoints across zero.
fn signed(data: &[u8], w: usize, h: usize, stride: usize) -> Vec<u8> {
    let mut out = [0, 0, 0, 255].repeat(w * h);
    for (i, block) in data.chunks_exact(stride).enumerate() {
        for (channel, b) in block.as_chunks::<8>().0.iter().enumerate() {
            let a = f32::from((b[0] as i8).max(-127));
            let z = f32::from((b[1] as i8).max(-127));
            let mut selectors = u64::from_le_bytes(*b) >> 16;
            for n in 0..16 {
                let x = i % w.div_ceil(4) * 4 + n % 4;
                let y = i / w.div_ceil(4) * 4 + n / 4;
                let code = (selectors & 7) as usize;
                selectors >>= 3;
                if x >= w || y >= h {
                    continue;
                }
                let v = match code {
                    0 => a,
                    1 => z,
                    6 if a <= z => -127.,
                    7 if a <= z => 127.,
                    _ => a + (z - a) * (code - 1) as f32 / if a > z { 7. } else { 5. },
                };
                out[(y * w + x) * 4 + channel] = (v * (255. / 127.)).round() as u8;
            }
        }
    }
    out
}
