//! A static BLAS must never carry holes to a different material.
use super::*;
use tileink::scene3d::{AddressMode, Msaa, Renderer3D, View, pbr};

pub(super) fn alpha_atlas(ctx: &NativeContext, reverse: bool) -> Result<pbr::Atlas> {
    // Mode 6 with identical alpha endpoints per block and zero indices.
    // One opaque half and one half with alpha 64/255. Invert the texture
    // without changing any of the UVs, vertex buffers or instance IDs.
    let mut level = Vec::new();
    for block in 0..(32 * 16) {
        let a: u128 = if (block % 32 < 16) == reverse {
            127
        } else {
            32
        };
        level.extend_from_slice(&(64u128 | (a << 49) | (a << 56)).to_le_bytes());
    }
    let (atlas, fence) = pbr::Atlas::upload_images(
        ctx,
        &[pbr::AtlasImage::Blocks {
            size: [128, 64],
            format: pbr::BlockFormat::Bc7,
            levels: &[level],
        }],
    )?;
    fence.wait()?;
    Ok(atlas)
}

pub(super) fn repeated_mask() -> pbr::Material {
    let mut mat = pbr::Material::default();
    mat.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    mat
}

pub(super) fn tiled_vertices() -> (Vec<Vertex>, Vec<u32>) {
    let mut points = Vec::new();
    let mut indices = Vec::new();
    for i in 0..16 {
        points.extend(vertices().map(|mut v| {
            v.uv = [v.position[0] / 8. - 0.5, v.position[1] / 8. + 0.625];
            v.position[0] += 10. * i as f32;
            v
        }));
        indices.extend([0, 1, 2, 0, 2, 3].map(|j| 4 * i + j));
    }
    (points, indices)
}

#[test]
fn static_bc7_cutout_follows_each_binding_and_repeat_seam() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let format = pbr::BlockFormat::Bc7;
    if !format.supported(&ctx) {
        return Ok(());
    }
    let left = alpha_atlas(&ctx, false)?;
    let right = alpha_atlas(&ctx, true)?;
    let (points, indices) = tiled_vertices();
    let mesh = Mesh::new(&ctx, &points, &indices)?;
    let chain = LodChain::new(&mesh);
    let mut mat = repeated_mask();
    let samples = [-3.999, -2., 0., 2., 3.999];
    let mut data: Vec<_> = samples.map(|x| [x, 0.25, -1., 0.]).into();
    data.extend([[0., 0., 1., 3.]; 5]);
    let rays = d.upload([5, 2], &data)?;
    let mut query = GpuQueries::new(&d, [5, 1])?;
    let mut cache = QueryCache::new(&d);
    let solid = [true; 5];
    let l = [true, false, true, true, true];
    let r = [true, true, true, false, true];
    for (atlas, cutoff, other, hits, eligible) in [
        (&left, None, None, solid, false),
        (&left, Some(0.5), None, l, true),
        (&left, Some(0.25), None, solid, false),
        (&right, Some(0.5), None, r, true),
        (&left, Some(0.5), Some(None), solid, false),
        (&left, Some(0.5), Some(Some(0.25)), solid, false),
        (&left, Some(0.5), Some(Some(0.5)), l, true),
        (&left, Some(0.5), None, l, true),
        (&left, None, None, solid, false),
    ] {
        mat.cutoff = cutoff;
        let mut second = mat.clone();
        second.cutoff = other.flatten();
        let instances = [
            pbr::Instance {
                geometry: &chain,
                material: 0,
                motion_id: 1,
                model: if other.is_some() {
                    Mat4::from_translation(200. * Vec3::X)
                } else {
                    Mat4::IDENTITY
                },
            },
            pbr::Instance {
                geometry: &chain,
                material: 1,
                motion_id: 2,
                model: Mat4::IDENTITY,
            },
        ];
        let scene = pbr::Scene {
            instances: &instances[..=usize::from(other.is_some())],
            materials: &[mat.clone(), second],
            atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        assert_eq!(
            view.opacity_mapped_triangles(),
            if eligible && d.supports_opacity_micromaps() {
                32
            } else {
                0
            }
        );
        query.run(view, &rays, 255)?.wait()?;
        for (i, (&hit, sample)) in hits.iter().zip(d.read_f32(query.texture())?).enumerate() {
            assert_eq!(
                sample[0] != 0.,
                hit,
                "ray {i}, cutoff {cutoff:?}, other {other:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn cutout_map_local_shadow_keeps_uv_rounding_at_alpha_edges() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !pbr::BlockFormat::Bc7.supported(&ctx) {
        return Ok(());
    }
    let atlas = alpha_atlas(&ctx, false)?;
    check_shadow_charts(&ctx, &d, &atlas, false)
}

#[test]
fn streaming_point_cutouts_preserve_shadows_when_charts_come_and_go() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let image = ctx.create_texture(2, 1)?;
    image
        .upload_rgba8(vec![255, 255, 255, 0, 255, 255, 255, 255])?
        .wait()?;
    let atlas = pbr::Atlas::from_gpu_layers(&image, 1)?;
    check_shadow_charts(&ctx, &d, &atlas, true)
}

fn check_shadow_charts(
    ctx: &NativeContext,
    d: &SamplingDevice,
    atlas: &pbr::Atlas,
    point: bool,
) -> Result<()> {
    let floor = Mesh::new(ctx, &vertices(), QUAD)?;
    let ground = LodChain::new(&floor);
    let mut mask = repeated_mask();
    mask.cutoff = Some(0.5);
    if point {
        let map = mask.maps[0].as_mut().ok_or("missing map")?;
        map.nearest = true;
        map.minification = pbr::Minification::Nearest;
        map.address = [AddressMode::Clamp; 2];
    }
    let materials = [pbr::Material::default(), mask];
    // The sheet is outside the camera. Repeating UVs far from zero make
    // a change in multiply-add rounding observable at hard alpha edges.
    let mut points = Vec::new();
    let mut indices = Vec::new();
    for i in 0..16 {
        points.extend(vertices().map(|v| Vertex {
            position: [4. + v.position[0] * 0.5 + i as f32 * 10., v.position[1], 1.],
            uv: if point {
                [0.5 + v.position[0] * 0.1, 0.5]
            } else {
                [4096.13 + v.position[0] * 0.483 + v.position[1] * 0.19, 0.5]
            },
            ..v
        }));
        indices.extend(QUAD.iter().map(|&j| 4 * i + j));
    }
    let size = [160, 120];
    let target = ctx.create_texture(size[0], size[1])?;
    let draw = |renderer: &mut Renderer3D, n: usize| -> Result<Vec<bool>> {
        let mesh = Mesh::new(ctx, &points[..4 * n], &indices[..6 * n])?;
        let sheet = LodChain::new(&mesh);
        let scene = pbr::Scene {
            atlas,
            instances: &[
                pbr::Instance {
                    geometry: &ground,
                    motion_id: 1,
                    model: Mat4::IDENTITY,
                    material: 0,
                },
                pbr::Instance {
                    geometry: &sheet,
                    motion_id: 2,
                    model: Mat4::IDENTITY,
                    material: 1,
                },
            ],
            materials: &materials,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    mode: TransportMode::Path,
                    samples: 1,
                    // Local transport (and indexed UV coverage) starts at two.
                    bounces: 2,
                    path_roulette: false,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[Light::lux([-4., 0., -1.], [10.; 3])],
            )?
            .wait()?;
        Ok(
            d.read_f32(renderer.ray_output().ok_or("missing shadow image")?)?
                .iter()
                .map(|p| p[0] > 0.01)
                .collect(),
        )
    };
    // A single quad uses the three vertex reads. Repeating it outside
    // the view makes the indexed table worthwhile without changing light.
    let mut control = Renderer3D::new(ctx);
    let reference = draw(&mut control, 1)?;
    let mut renderer = Renderer3D::new(ctx);
    renderer.set_ray_streaming(point);
    let indexed = draw(&mut renderer, 16)?;
    if point {
        // Keep the stochastic sample index equal across the two paths. Reverse
        // the UV storage choice on each draw without changing the visible sheet.
        for (a, b) in [(16, 1), (1, 16)] {
            let expected = draw(&mut control, a)?;
            let actual = draw(&mut renderer, b)?;
            assert_eq!(actual.len(), expected.len());
            assert_eq!(
                actual.iter().zip(&expected).filter(|(i, j)| i != j).count(),
                0,
                "incorrect shadow after switching UV storage"
            );
        }
    }
    let lit = reference.iter().filter(|&&v| v).count();
    assert!(
        lit > reference.len() / 4 && lit < 3 * reference.len() / 4,
        "{lit} lit pixels"
    );
    assert_eq!(
        reference
            .iter()
            .zip(indexed)
            .filter(|(a, b)| **a != *b)
            .count(),
        0
    );
    ctx.check_validation()?;
    Ok(())
}
