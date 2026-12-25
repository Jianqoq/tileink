//! Build an equal-solid-angle tree once per panorama. The dynamic light
//! distribution can then learn about each patch independently.
use super::{GpuEnvironment, NativeShaderBatch, NativeTexture, Result, resident};

const SIDE: u32 = 1024;
const ROOTS: u32 = 16 + 3 * 20;
const LEAVES: u32 = 1 + 3 * 12;
pub(in super::super) const PATCH_COUNT: u32 = ROOTS * LEAVES;
pub(in super::super) const PATCH_DEFINES: &str =
    include_str!("../../../../../shaders/sampling/scene/env_quads.hlsli");
const SHARED: &str = "uint4 nodes[96];\nfloat priority[96];\nuint selected;";

impl GpuEnvironment {
    pub(in super::super) fn can_partition(&self) -> bool {
        // Broad skies use a receiver-dependent cosine proposal. Keep that
        // mixture and avoid expanding small or constant maps into many lights.
        self.cosine_mix == 0.
            && self.extent[0] >= SIDE
            && self.extent[1] >= SIDE / 2
            && self.device.context.capabilities().max_texture_dimension >= PATCH_COUNT
    }

    pub(in super::super) fn patches(&self) -> Result<&NativeTexture> {
        if let Some(atlas) = self.proposal.patches.get() {
            return Ok(atlas);
        }
        let atlas = resident::texture(&self.device, [PATCH_COUNT, 3])?;
        let mip = resident::texture(&self.device, [SIDE + SIDE / 2, SIDE])?;
        let mut b = NativeShaderBatch::new(&self.device.context);
        let src = b.import_texture(&self.table)?;
        let levels = b.overwrite_texture(&mip)?;
        let out = b.overwrite_texture(&atlas)?;
        let mut cfg = resident::params([SIDE, SIDE]);
        cfg[0][2..].copy_from_slice(&self.extent[..2]);
        let settings = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
        let project = resident::build(
            [SIDE, SIDE],
            &["radiance"],
            PATCH_DEFINES,
            "",
            include_str!("../../../../../shaders/sampling/scene/env_project.hlsli"),
        )?;
        b.record(&project, &[settings, src, levels])?;
        let mut side = SIDE / 2;
        while side >= 4 {
            let reduce = resident::build(
                [side, side],
                &[],
                PATCH_DEFINES,
                "",
                include_str!("../../../../../shaders/sampling/scene/env_reduce.hlsli"),
            )?;
            cfg[1][0] = side;
            let step = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
            b.record(&reduce, &[step, levels])?;
            side /= 2;
        }
        // Split the initial 4x4 grid as a unit. The second dispatch can
        // independently refine each root and publish its reverse links.
        for groups in [1, ROOTS] {
            let split = resident::build(
                [8 * groups, 8],
                &["pyramid"],
                PATCH_DEFINES,
                SHARED,
                include_str!("../../../../../shaders/sampling/scene/env_partition.hlsli"),
            )?;
            cfg[1][0] = groups;
            let step = b.buffer(bytemuck::bytes_of(&cfg).to_vec())?;
            b.record(&split, &[step, levels, out])?;
        }
        let _job = b.submit()?;
        Ok(self.proposal.patches.get_or_init(|| atlas))
    }
}

#[test]
fn sky_patches_cover_the_sphere_and_keep_the_original_panorama() -> Result<()> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let device = super::SamplingDevice::new(&ctx);
    let mut pixels = vec![[1.0; 3]; 1024 * 512];
    // White background plus a narrow, bright red polar cap.
    pixels[..1024 * 8].fill([8192., 1., 1.]);
    let sky = GpuEnvironment::from_latlong(&device, [1024, 512], &pixels)?;
    assert!(sky.can_partition());
    let before = device.read_f32(sky.distribution(false)?)?;
    let rotated = sky.rotated([0., 1., 0., 0.])?;
    let atlas = sky.patches()?;
    assert!(std::ptr::eq(atlas, rotated.patches()?));
    let data = device.read_f32(atlas)?;
    assert_eq!(before, device.read_f32(rotated.distribution(false)?)?);
    let n = PATCH_COUNT as usize;
    let (colors, rest) = data.split_at(n);
    let (cells, links) = rest.split_at(n);
    let mut area = 0.;
    let mut mean = 0.;
    for (i, &[x, y, pitch, pdf]) in cells.iter().enumerate() {
        assert!(pitch >= 1. / SIDE as f32 && pitch < 1.);
        assert!((pdf * pitch * pitch * 4. * std::f32::consts::PI - 1.).abs() < 1e-5);
        assert_eq!(colors[i][1..3], [1., 1.]);
        mean += colors[i][0] * pitch * pitch;
        area += pitch * pitch;
        // Check all four corners, including the root boundary and the
        // smallest addressable cell, against the independently stored IDs.
        for u in [x, x + pitch - 1. / SIDE as f32] {
            for v in [y, y + pitch - 1. / SIDE as f32] {
                let a = (u * SIDE as f32) as usize;
                let b = (v * SIDE as f32) as usize;
                let mut id = links[b >> 8][a >> 8] as usize;
                for shift in (0..8).rev() {
                    if id < n {
                        break;
                    }
                    let child = ((a >> shift) & 1) + 2 * ((b >> shift) & 1);
                    id = links[id - n][child] as usize;
                }
                assert_eq!(id, i);
            }
        }
    }
    assert_eq!(area, 1.);
    let expected = 1. + 8191. * (1. - (std::f32::consts::PI / 64.).cos()) * 0.5;
    assert!((mean / expected - 1.).abs() < 0.03, "{mean} vs {expected}");
    ctx.check_validation()
}
