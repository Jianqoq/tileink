use super::*;

#[test]
fn wavefront_matches_direct_for_empty_sparse_and_mixed_paths() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.tracked_queries(&mut cache)?;
    let mut q = GpuQueries::new(&d, [33, 19])?;
    let n = 33 * 19;
    for stride in [1, 0, 17, 2, 1, 3] {
        let mut data = vec![[0.; 4]; n];
        for i in 0..n {
            data[i][0] = i as f32 * 0.01;
            data.push(
                if stride == 0 || (stride == 3 && i == n - 1) || (stride != 3 && i % stride != 0) {
                    [0., 0., 0., if i % 2 == 0 { 1. } else { 0. }]
                } else {
                    [
                        if stride == 3 {
                            0.
                        } else if i % 4 < 2 {
                            -1.5
                        } else {
                            1.5
                        },
                        0.,
                        1.,
                        if i % 3 == 0 { 2. } else { 0.25 },
                    ]
                },
            );
        }
        let rays = d.upload([33, 38], &data)?;
        q.run(view, &rays, 255)?.wait()?;
        let original = d.read_f32(q.texture())?;
        // Zero direction terminates a path even with a positive ray extent.
        // Dead lanes must overwrite all three planes after a dense dispatch.
        for i in 0..n {
            if data[n + i][2] == 0. {
                assert_eq!(original[i], [0., 0., 0., -1.]);
                assert_eq!(original[i + n], [0.; 4]);
                assert_eq!(original[i + 2 * n], [0.; 4]);
            }
        }
        assert!(q.run_queued(view, &rays, 255, f32::NAN).is_err());
        // Cover empty first/second buckets, both partial groups and all dead.
        for split in [0.125, 1., 4.] {
            q.run_queued(view, &rays, 255, split)?.wait()?;
            for (i, (a, b)) in original.iter().zip(d.read_f32(q.texture())?).enumerate() {
                assert_eq!(*a, b, "stride {stride} split {split} sample {i}");
            }
        }
    }
    Ok(())
}

#[test]
fn scattered_rays_match_direct_across_partial_workgroups() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    use tileink::scene3d::{Msaa, pbr};
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([1, 1], &[255; 4][..])])?;
    upload.wait()?;
    let mut cache = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [129, 67])?;
    let n = 129 * 67;
    // Alternate the fixed-function and any-hit variants on the same query.
    // A rejected layer must produce misses and leave invalid lanes untouched.
    for (cutoff, opacity, mapped) in [
        (None, 1., false),
        // Both layouts have zero mask textures but different coverage code.
        (Some(0.5), 0., false),
        (None, 1., false),
        (Some(0.5), 1., false),
        (Some(0.5), 0., false),
        (Some(0.5), 1., true),
        (Some(0.5), 0., true),
        (None, 1., false),
    ] {
        let mut material = pbr::Material {
            cutoff,
            color: [1., 1., 1., opacity],
            ..Default::default()
        };
        if mapped {
            material.maps[0] = Some(pbr::Map {
                image: 0,
                uv: 0,
                address: [tileink::scene3d::AddressMode::Repeat; 2],
                nearest: true,
                minification: pbr::Minification::default(),
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            });
        }
        let scene = pbr::Scene {
            instances: &[pbr::Instance {
                motion_id: 1,
                material: 0,
                geometry: &chain,
                model: Mat4::from_translation(Vec3::Z * 0.5),
            }],
            materials: &[material],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        // Exercise both ends of the compact list, repeating after a dense
        // submission. A stale launch header must never survive a mode switch.
        for stride in [8, 1, 8] {
            let mut data = vec![[0.; 4]; 2 * n];
            for i in (0..n).step_by(stride) {
                let mut dir = [0., 0., 1., if (i / stride) % 5 == 0 { 2. } else { 1. }];
                let axis = (i / stride) % 3;
                dir[axis] = if (i / stride) % 2 == 0 { -2. } else { 2. };
                data[i] = [-0.5 * dir[0], -0.5 * dir[1], 0.5 - 0.5 * dir[2], 0.];
                data[n + i] = dir;
            }
            let rays = d.upload([129, 134], &data)?;
            q.run(view, &rays, 255)?.wait()?;
            let reference = d.read_f32(q.texture())?;
            assert_eq!(
                reference[..n].iter().filter(|v| v[3] == 1.).count(),
                if opacity == 0. { 0 } else { n.div_ceil(stride) }
            );
            for split in [0.5, 1., 2.] {
                q.run_queued(view, &rays, 255, split)?.wait()?;
                let got = d.read_f32(q.texture())?;
                for (i, (a, b)) in got.iter().zip(&reference).enumerate() {
                    assert_eq!(a, b, "split {split} lane {i}");
                }
            }
        }
    }
    Ok(())
}
