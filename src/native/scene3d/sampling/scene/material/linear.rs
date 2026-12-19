//! A bounded linear-light cache for the Local level-zero sampler. Keep the
//! original atlas and palette intact for coverage, comparisons and other passes.
use super::super::{QueryView, alpha_pack, invalid};
use super::{Buffer, Evaluation, NativeError, NativeShaderBatch, NativeTexture, Res, Result, bind};
use crate::ShaderTextureFormat;
use std::collections::HashMap;

pub(super) struct Page {
    image: NativeTexture,
    table: Buffer,
    data: Vec<u8>,
    corners: Vec<bool>,
}

const ZERO_UV: u32 = 1 << 24; // Mesh::uv_pattern's valid marker and no corner bits.
const MAX_TEXELS: u32 = 32 * 1024 * 1024 / 16;

struct Plan {
    data: Vec<u8>,
    copies: Vec<[[u32; 4]; 2]>,
    size: [u32; 2],
    corners: Vec<bool>,
}

fn plan(data: &[u8], width: u32, limit: u32, mut corners: Vec<bool>) -> Option<Plan> {
    let mut data = data.to_vec();
    let stride = u32::from_ne_bytes(data[..4].try_into().ok()?) as usize * 16;
    let mut start = 0u32;
    let mut copies = vec![];
    let mut unique = HashMap::new();
    for (row, corner) in data[16..].chunks_exact_mut(stride).zip(&mut corners) {
        let rect = &mut row[16 * 16..17 * 16];
        let src = bytemuck::pod_read_unaligned::<[f32; 4]>(rect).map(|x| x as u32);
        let [_, _, w, h] = src;
        if w == 0 {
            *corner = false;
            continue;
        }
        *corner &= w > 2 || h > 2;
        let [dw, dh] = if *corner { [2, 2] } else { [w, h] };
        let dst = if let Some(&d) = unique.get(&(src, *corner)) {
            d
        } else {
            let d = [start % width, start / width, dw, dh];
            start = start.checked_add(dw.checked_mul(dh)?)?;
            if start > MAX_TEXELS {
                return None;
            }
            copies.push([src, d]);
            unique.insert((src, *corner), d);
            d
        };
        rect.copy_from_slice(bytemuck::bytes_of(&dst.map(|x| x as f32)));
    }
    let height = start.div_ceil(width);
    (height > 0 && height <= limit).then_some(Plan {
        data,
        copies,
        size: [width, height],
        corners,
    })
}

impl Page {
    fn build(source: &NativeTexture, plan: Plan) -> Result<Self> {
        let shader = concat!(
            "#define BLEND lerp\n#define TI_DECODE_ONLY 1\n",
            include_str!("../../../../../shaders/surface.hlsli"),
            "\n",
            include_str!("../../../../../shaders/sampling/scene/linear_pack.hlsl")
        );
        let ctx = &source.context;
        let format = ShaderTextureFormat::Rgba32Float;
        let image = ctx.create_texture_format(plan.size, 1, false, format)?;
        let mut batch = NativeShaderBatch::new(ctx);
        let src = batch.import_texture(source)?;
        let dst = batch.overwrite_texture(&image)?;
        for copy in plan.copies {
            let [_, _, w, h] = copy[1];
            let args = [batch.buffer(bytemuck::bytes_of(&copy).to_vec())?, src, dst];
            batch.record(
                &alpha_pack::pipeline([w, h], shader.to_owned(), format, 32)?,
                &args,
            )?;
        }
        let table = Buffer::new(&ctx.adapter, plan.data.len()).map_err(NativeError::Recording)?;
        let _job = batch.submit()?;
        Ok(Self {
            image,
            table,
            data: plan.data,
            corners: plan.corners,
        })
    }
}

fn supports(corners: &[bool], placements: impl IntoIterator<Item = (usize, u32)>) -> bool {
    placements
        .into_iter()
        .all(|(row, pattern)| pattern == ZERO_UV || !corners.get(row).copied().unwrap_or(false))
}

impl Evaluation {
    pub(in crate::native::scene3d::sampling::scene) fn prepare_linear_page(
        &self,
        scene: &QueryView,
    ) -> Result<bool> {
        if self.linear.get().is_none() {
            let mut corners = vec![true; self.solid_rows.len()];
            for key in &scene.keys {
                if let Some(c) = corners.get_mut(key.material) {
                    *c &= key.uv_pattern == ZERO_UV;
                }
            }
            let source = &self.images[0];
            let limit = source.context.capabilities().max_texture_dimension;
            let packed = plan(&self.data, source.size[0].min(2048), limit, corners)
                .map(|p| Page::build(source, p))
                .transpose()?;
            let _ = self.linear.set(packed);
        }
        // Geometry and material assignments can change while the encoded
        // palette stays byte-identical. Never sample cropped data then.
        Ok(self.linear.get().and_then(Option::as_ref).is_some_and(|p| {
            supports(
                &p.corners,
                scene.keys.iter().map(|k| (k.material, k.uv_pattern)),
            )
        }))
    }

    pub(in crate::native::scene3d::sampling::scene) fn append_linear(
        &self,
        b: &mut NativeShaderBatch,
        args: &mut Vec<Res>,
    ) -> Result<()> {
        let p = self
            .linear
            .get()
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("missing linear color page"))?;
        args.push(bind(b, &p.table, &p.data)?);
        let image = b.import_texture(&p.image)?;
        args.push(b.texture_table(&[image])?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(rect: [f32; 4]) -> Vec<u8> {
        let mut data = bytemuck::bytes_of(&[17u32, 3, 0, 0]).to_vec();
        for _ in 0..3 {
            data.extend_from_slice(&[0; 16 * 16]);
            data.extend_from_slice(bytemuck::bytes_of(&rect));
        }
        data
    }

    #[test]
    fn remap_reuses_identical_footprints_and_limits_allocation() {
        let data = encoded([1., 0., 3., 3.]);
        let p = plan(&data, 4, 4, vec![false, true, true]).unwrap();
        assert_eq!(p.size, [4, 4]);
        assert_eq!(
            p.copies,
            [[[1, 0, 3, 3], [0, 0, 3, 3]], [[1, 0, 3, 3], [1, 2, 2, 2]]]
        );
        assert_eq!(p.data[16 + 17 * 16..16 + 34 * 16], p.data[16 + 34 * 16..]);
        assert_eq!(data, encoded([1., 0., 3., 3.]));
        assert!(plan(&data, 4, 3, vec![false, true, true]).is_none());
        assert!(
            plan(
                &encoded([0., 0., 4096., 4096.]),
                2048,
                16384,
                vec![false; 3]
            )
            .is_none()
        );
        assert!(plan(&encoded([0.; 4]), 4, 4, vec![true; 3]).is_none());
        assert!(supports(&p.corners, [(1, ZERO_UV), (0, 0)]));
        assert!(!supports(&p.corners, [(1, ZERO_UV), (1, 0)]));
        assert!(!supports(&p.corners, [(2, ZERO_UV | 1)]));
    }

    #[test]
    #[cfg(feature = "dx12")]
    fn linear_page_preserves_srgb_alpha_and_wrapped_corners() -> Result<()> {
        let ctx = crate::scene3d::lifetime_tests::context()?;
        let source = ctx.create_texture(4, 4)?;
        let rgba = (0..16u8)
            .flat_map(|i| [i, 17 * i, 255 - 17 * i, 15 * i])
            .collect::<Vec<_>>();
        source.upload_rgba8(rgba.clone())?.wait()?;
        let p = plan(&encoded([1., 0., 3., 3.]), 4, 4, vec![false, true, true]).unwrap();
        let page = Page::build(&source, p)?;
        let device = super::super::SamplingDevice::new(&ctx);
        let pixels = device.read_f32(&page.image)?;
        for (actual, i) in pixels.iter().zip([1, 2, 3, 4, 5, 6, 7, 8, 9, 1, 3, 7, 9]) {
            for j in 0..4 {
                let c = f32::from(rgba[i * 4 + j]) / 255.;
                let expected = if j == 3 {
                    c
                } else if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                };
                assert!((expected - actual[j]).abs() < 1e-6);
            }
        }
        assert_eq!(pixels[9..13], [pixels[0], pixels[2], pixels[6], pixels[8]]);
        Ok(())
    }
}
