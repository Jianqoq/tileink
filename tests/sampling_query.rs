#![cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "sampling_query/clusters.rs"]
mod clusters;
#[path = "sampling_query/continuations.rs"]
mod continuations;
#[path = "sampling_query/coverage.rs"]
mod coverage;
#[path = "sampling_query/cutouts.rs"]
mod cutouts;
#[path = "support/graphics.rs"]
mod graphics;
#[path = "sampling_query/hybrid.rs"]
mod hybrid_tests;
#[path = "sampling_query/integration.rs"]
mod integration;
#[path = "sampling_query/light_bindings.rs"]
mod light_bindings;
#[path = "sampling_query/light_physics.rs"]
mod light_physics;
#[path = "sampling_query/light_quality.rs"]
mod light_quality;
#[path = "sampling_query/light_sampling.rs"]
mod light_sampling;
#[path = "sampling_query/light_secondary.rs"]
mod light_secondary;
#[path = "sampling_query/light_selection.rs"]
mod light_selection;
#[path = "sampling_query/lights.rs"]
mod lights;
#[path = "sampling_query/nee_at.rs"]
mod nee_at;
#[path = "sampling_query/plugins.rs"]
mod plugins;
#[path = "sampling_query/point_path.rs"]
mod point_path;
#[path = "sampling_query/pose_lod.rs"]
mod pose_lod;
#[path = "sampling_query/progressive.rs"]
mod progressive;
#[path = "sampling_query/rigid_stream.rs"]
mod rigid_stream;
#[path = "sampling_query/transport.rs"]
mod transport;
#[path = "sampling_query/visibility.rs"]
mod visibility;
use glam::{Mat4, Vec3};
use tileink::scene3d::sampling::{SamplingDevice, scene::*};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

use tileink::{
    NativeContext, NativeTexture,
    scene3d::{LodChain, Mesh, Scene3D, SceneInstance, Vertex},
};
const QUAD: &[u32] = &[0, 1, 2, 2, 3, 0];
fn vertices() -> [Vertex; 4] {
    [[-4., -4., 0.], [4., -4., 0.], [4., 4., 0.], [-4., 4., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0., 0.],
    })
}
fn device() -> Result<Option<(NativeContext, SamplingDevice)>> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    if d.supports_ray_queries() {
        return Ok(Some((ctx, d)));
    }
    assert!(
        std::env::var_os("TILEINK_REQUIRE_RAY_QUERY").is_none(),
        "missing hardware support"
    );
    assert!(GpuQueries::new(&d, [1, 1]).is_err());
    Ok(None)
}
fn layer<'a>(geometry: &'a LodChain<'a>, albedo: &'a NativeTexture, z: f32) -> SceneInstance<'a> {
    SceneInstance {
        geometry,
        model: Mat4::from_translation(Vec3::Z * z),
        albedo,
        tint: [1.; 4],
    }
}
fn layers<'a>(
    ctx: &NativeContext,
    mesh: &'a LodChain<'a>,
    albedo: &'a NativeTexture,
    depths: &[f32],
) -> Result<Scene3D<'a>> {
    let mut scene = Scene3D::new(ctx);
    for (i, &z) in depths.iter().enumerate() {
        scene.set(i as u64, layer(mesh, albedo, z))?;
    }
    Ok(scene)
}
const fn flag(id: u64) -> QueryFlags {
    QueryFlags {
        mask: 1,
        endpoints: id == 1,
    }
}

#[test]
fn closest_triangle_mask_interval_and_queued_refit() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let mut source = layers(&ctx, &chain, &tex, &[3., 1.])?;
    let flags = |id| QueryFlags {
        mask: if id == 0 { 2 } else { 1 },
        endpoints: false,
    };
    let scene = source.queries(&mut cache, flags)?;
    assert_eq!(scene.mesh_count(), 1);
    assert_eq!(scene.instance_id(2), Some(1));
    let mut queries = GpuQueries::new(&d, [5, 1])?;
    let rays = d.upload(
        [5, 2],
        &[
            [2., 0., 0., 0.],
            [-2., 0., 0., 0.],
            [9., 0., 0., 0.],
            [0., 0., 0., 0.],
            [2., 0., 0., 1.25],
            [0., 0., 1., 8.],
            [0., 0., 1., 2.],
            [0., 0., 1., 4.],
            [0.; 4],
            [0., 0., 1., 4.],
        ],
    )?;
    let _job = queries.run(scene, &rays, 3)?;
    let a = d.read_f32(queries.texture())?;
    assert_eq!(a[0], [2., 1., 1., 1.]);
    assert_eq!(a[1], [2., 2., 1., 1.]);
    assert_eq!(a[2], [0.; 4]);
    assert_eq!(a[3][3], -1.);
    assert_eq!(a[4], [1., 1., 3., 1.]);
    assert_eq!(a[5], [0., 0., -1., 0.]);
    assert_eq!(&a[10][..2], &[0.25, 0.5]);
    let _job = queries.run(scene, &rays, 2)?;
    let b = d.read_f32(queries.texture())?;
    assert_eq!(b[0], [1., 1., 3., 1.]);
    assert_eq!(b[1], [0.; 4]);
    source.set(1, layer(&chain, &tex, 6.))?;
    let moved = source.queries(&mut cache, flags)?;
    let _job = queries.run(moved, &rays, 3)?;
    drop((source, cache, rays));
    assert_eq!(d.read_f32(queries.texture())?[0], [1., 1., 3., 1.]);
    Ok(())
}

#[test]
fn reject_bad_mesh_and_transform_before_traversal() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let mut source = Scene3D::new(&ctx);
    assert!(source.queries(&mut cache, flag).is_err());
    for indices in [&[0, 1][..], &[0, 1, 4]] {
        assert!(Mesh::new(&ctx, &vertices(), indices).is_err());
    }
    // A lathed pole can repeat a vertex without invalidating its other
    // triangles. Keep primitive indices stable and reject uniform endpoints.
    let mixed = Mesh::new(&ctx, &vertices(), &[1, 1, 2, 0, 1, 2])?;
    let chain_mixed = LodChain::new(&mixed);
    let mut poles = Scene3D::new(&ctx);
    poles.set(1, layer(&chain_mixed, &tex, 0.))?;
    assert!(poles.queries(&mut cache, |_| QueryFlags::default()).is_ok());
    assert!(poles.queries(&mut cache, flag).is_err());
    let flat = Mesh::new(&ctx, &vertices(), &[1, 1, 2])?;
    let degenerate = LodChain::new(&flat);
    source.set(0, layer(&degenerate, &tex, 0.))?;
    assert!(source.queries(&mut cache, flag).is_err());
    for transform in [
        Mat4::ZERO,
        Mat4::from_scale(Vec3::new(1., 0., 2.)),
        Mat4::NAN,
    ] {
        assert!(
            source
                .set(
                    0,
                    SceneInstance {
                        model: transform,
                        ..layer(&chain, &tex, 0.)
                    }
                )
                .is_err()
        );
    }
    Ok(())
}

fn enclosure<'a>(
    ctx: &NativeContext,
    chain: &'a LodChain<'a>,
    tex: &'a NativeTexture,
) -> Result<Scene3D<'a>> {
    let mut source = Scene3D::new(ctx);
    for (i, axis) in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
        .into_iter()
        .enumerate()
    {
        let tangent = if axis.x == 0. { Vec3::X } else { Vec3::Y };
        source.set(
            i as u64,
            SceneInstance {
                model: Mat4::from_cols(
                    (tangent * 0.25).extend(0.),
                    (axis.cross(tangent) * 0.25).extend(0.),
                    axis.extend(0.),
                    axis.extend(1.),
                ),
                ..layer(chain, tex, 0.)
            },
        )?;
    }
    Ok(source)
}

#[path = "sampling_query/shared.rs"]
mod shared;
#[path = "sampling_query/streaming.rs"]
mod streaming;

#[path = "sampling_query/preparation.rs"]
mod preparation;

#[path = "sampling_query/partition.rs"]
mod partition;

#[test]
fn gpu_rows_update_resident_instances_and_return_to_host() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let albedo = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &albedo, &[3.])?;
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[0., 0., 0., 0.], [0., 0., 1., 10.]])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        assert!(cache.gpu_transforms(&rays).is_err());
        q.run(scene.tracked_queries(&mut cache)?, &rays, 255)?
            .wait()?;
        for z in [1., 2., 2., f32::NAN] {
            let rows = d.upload(
                [1, 3],
                &[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., z]],
            )?;
            let view = cache.gpu_transforms(&rows)?;
            if z == 2. {
                assert!(view.stats().upload_bytes <= 48);
            }
            q.run(view, &rays, 255)?.wait()?;
            let result = d.read_f32(q.texture())?[0];
            assert_eq!(result[2], if z.is_finite() { z } else { 2. });
        }
        q.run(scene.tracked_queries(&mut cache)?, &rays, 255)?
            .wait()?;
        assert_eq!(d.read_f32(q.texture())?[0][2], 3.);
    }
    Ok(())
}

#[path = "sampling_query/queries.rs"]
mod queries;

#[test]
fn shared_visibility_preserves_primary_hits_across_material_layouts() -> Result<()> {
    use tileink::scene3d::pbr;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let view = source.queries(&mut cache, flag)?;
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let mut plain = GpuVisibility::new(&d, [13, 7])?;
    plain.run(view, PrimaryCamera::default())?.wait()?;
    let expected = d.read_f32(plain.hits())?;
    for (packed, output, roughness) in [
        (false, MaterialOutput::Full, 1.),
        (true, MaterialOutput::Core, 0.),
        (true, MaterialOutput::Core, 0.5),
    ] {
        let mut vis = GpuVisibility::new(&d, [13, 7])?;
        vis.set_packed_surfaces(packed)?;
        vis.request_materials(
            &atlas,
            &[pbr::Material {
                roughness,
                ..Default::default()
            }],
            output,
            None,
        )?;
        vis.run(view, PrimaryCamera::default())?.wait()?;
        assert_eq!(expected, d.read_f32(vis.hits())?);
        assert!(vis.materials().is_some());
    }
    Ok(())
}
