#![cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "sampling_query/clusters.rs"]
mod clusters;
#[path = "sampling_query/coverage.rs"]
mod coverage;
#[path = "sampling_query/deferred.rs"]
mod deferred;
#[path = "support/graphics.rs"]
mod graphics;
#[path = "sampling_query/integration.rs"]
mod integration;
#[path = "sampling_query/light_bindings.rs"]
mod light_bindings;
#[path = "sampling_query/light_enhanced.rs"]
mod light_enhanced;
#[path = "sampling_query/light_paths.rs"]
mod light_paths;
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
#[path = "sampling_query/plugins.rs"]
mod plugins;
#[path = "sampling_query/transport.rs"]
mod transport;
#[path = "sampling_query/visibility.rs"]
mod visibility;
use glam::{Mat4, Vec3};
use tileink::scene3d::sampling::{
    SamplingDevice,
    restir::{Settings, Strategy},
    scene::*,
};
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

const fn frame(number: u32) -> CameraFrame<'static> {
    CameraFrame {
        number,
        generation: 0,
        view_projection: Mat4::IDENTITY,
        draws: 4,
        candidates: 3,
        allocation: None,
    }
}

#[test]
fn resident_visibility_tracks_camera_and_invalidates_moved_occluders() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let mut source = layers(&ctx, &chain, &tex, &[0.5, -2., 3.])?;
    let scene = source.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    assert!(sampler.texture().is_none());
    assert!(
        sampler
            .run(
                scene,
                CameraFrame {
                    view_projection: Mat4::ZERO,
                    ..frame(0)
                }
            )
            .is_err()
    );
    let _first = sampler.run(scene, frame(0))?;
    let scene = source.queries(&mut cache, flag)?;
    let _next = sampler.run(
        scene,
        CameraFrame {
            view_projection: Mat4::from_translation(Vec3::X * (2. / 13.)),
            ..frame(1)
        },
    )?;
    let open = sampler.read()?;
    assert!(
        open.iter().all(|v| (v.rgb[0] - 1.).abs() < 1e-5),
        "{:?}",
        open.iter()
            .enumerate()
            .filter(|(_, v)| (v.rgb[0] - 1.).abs() >= 1e-5)
            .take(4)
            .collect::<Vec<_>>()
    );
    assert!(open.iter().any(|v| v.age > 0));
    let screen = d.read_f32(sampler.receivers().unwrap())?;
    assert_eq!(screen[0], [0., 0., -1., 0.5]);
    assert!((screen[2 * 117 + 7][0] + 1.).abs() < 1e-4);
    source.set(2, layer(&chain, &tex, -1.))?;
    let _last = sampler.run(source.queries(&mut cache, flag)?, frame(2))?;
    assert!(
        sampler
            .read()?
            .iter()
            .all(|v| v.key.is_none() && v.rgb == [0.; 3] && v.age == 0)
    );
    source.set(2, layer(&chain, &tex, 3.))?;
    let scene = source.queries(&mut cache, flag)?;
    let _back = sampler.run(scene, frame(3))?;
    assert!(
        sampler
            .read()?
            .iter()
            .all(|v| v.key.is_some() && v.age == 0)
    );
    let _sky = sampler.run(
        scene,
        CameraFrame {
            view_projection: Mat4::from_translation(Vec3::X * 10.),
            ..frame(4)
        },
    )?;
    assert!(sampler.read()?.iter().all(|v| v.key.is_none()));
    Ok(())
}

#[test]
fn geometry_history_matches_four_plane_callbacks_in_motion() -> Result<()> {
    use tileink::scene3d::sampling::restir::{GpuSparse, Inputs};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.5, -2., 2.])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |_| flag(1))?;
    let size = [17, 9];
    // Cover both history destinations, including resets where the
    // compact seed image must never become public.
    for (strategy, edges, rounds) in [
        (Strategy::Direct, 1, 0),
        (Strategy::Direct, 1, 1),
        (Strategy::Indirect, 2, 2),
        (Strategy::Path, 3, 3),
        (Strategy::Enhanced, 4, 2),
    ] {
        let mut s = Settings::new(strategy);
        s.spatial_passes = rounds;
        s.compact_replay = strategy == Strategy::Enhanced;
        let mut camera = GpuSceneSampler::new(&d, size, s, edges)?;
        // Public callbacks retain the general RGB, Jacobian and topology.
        // They also select the anchor afresh on every shift.
        let code = format!(
            "#define TI_SEGMENTS {edges}u\n{}",
            include_str!("../src/shaders/sampling/scene/transport.hlsli")
        );
        let mut reference = GpuSparse::new_scene(&d, size, s, &code)?;
        for number in 0..4 {
            let input = CameraFrame {
                // Include uncovered pixels and a partially occupied workgroup.
                view_projection: Mat4::from_translation(Vec3::X * (4.0 + number as f32 / 17.)),
                candidates: [1, 3, 8, 2][number as usize],
                ..frame(number)
            };
            camera.run(scene, input)?.wait()?;
            reference
                .run_scene(Inputs {
                    number,
                    generation: 0,
                    receivers: camera.receivers().unwrap(),
                    proposals: scene,
                    draws: input.draws,
                    candidates: input.candidates,
                    allocation: None,
                })?
                .wait()?;
            assert_eq!(camera.texture().unwrap().size(), (17, 3 * 9));
            assert_eq!(reference.texture().unwrap().size(), (17, 4 * 9));
            let result = camera.read()?;
            assert!(result.iter().any(|x| x.key.is_some_and(|k| k > 65535)));
            for (a, b) in result.iter().zip(reference.read()?) {
                assert_eq!(
                    (a.key, a.age, a.origin),
                    (b.key, b.age, b.origin),
                    "{strategy:?} frame {number}"
                );
                assert_eq!(
                    (a.rgb, a.weight, a.confidence, a.duplication),
                    (b.rgb, b.weight, b.confidence, b.duplication)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn hardware_replay_matches_compacted_jobs_with_partial_tiles() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let source = layers(&ctx, &chain, &tex, &[0.5, -2., 2.])?;
    let scene = source.queries(&mut cache, flag)?;
    let allocation = d.upload([11, 7], &[[3., 0., 0., 0.]; 77])?;
    for (strategy, segments) in [
        (Strategy::Indirect, 2),
        (Strategy::Path, 3),
        (Strategy::Enhanced, 4),
    ] {
        let run = |compact_replay| -> Result<_> {
            let settings = Settings {
                compact_replay,
                ..Settings::new(strategy)
            };
            let mut sampler = GpuSceneSampler::new(&d, [11, 7], settings, segments)?;
            for i in 0..4 {
                let _job = sampler.run(
                    scene,
                    CameraFrame {
                        allocation: Some(&allocation),
                        ..frame(i)
                    },
                )?;
            }
            Ok(sampler.read()?)
        };
        let a = run(false)?;
        let b = run(true)?;
        assert!(a.iter().any(|v| v.age > 0 && v.rgb[0] > 0.), "{strategy:?}");
        for (x, y) in a.iter().zip(b) {
            assert_eq!(x.key, y.key, "{strategy:?}");
            assert!(
                x.rgb[0].is_finite() && (x.rgb[0] - y.rgb[0]).abs() < 1e-5,
                "{strategy:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn open_segments_exclude_both_endpoints_at_oblique_angles() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(
        &d,
        [25, 17],
        Settings {
            history_limit: 0,
            spatial_passes: 0,
            ..Settings::new(Strategy::Direct)
        },
        1,
    )?;
    let mut source = layers(&ctx, &chain, &tex, &[0.5, -0.125])?;
    let scene = source.queries(&mut cache, flag)?;
    let _job = sampler.run(
        scene,
        CameraFrame {
            draws: 64,
            ..frame(0)
        },
    )?;
    let open = sampler.read()?;
    let bad = open.iter().filter(|e| e.rgb[0] != 1.).count();
    source.set(2, layer(&chain, &tex, -0.124_999))?;
    let thin = source.queries(&mut cache, flag)?;
    let _job = sampler.run(
        thin,
        CameraFrame {
            draws: 64,
            ..frame(1)
        },
    )?;
    assert!(sampler.read()?.iter().all(|e| e.rgb[0] == 0.));
    assert_eq!(bad, 0, "{:?}", open.iter().find(|e| e.rgb[0] != 1.));
    Ok(())
}

// Each isotropic query starting on a convex box has probability 1/2 of
// entering the box and finding another face. Final segments stay inside.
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

#[test]
fn replay_in_a_closed_box_matches_the_known_measure() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    if d.supports_partitioned_queries() {
        cache.policy.tlas.mode = TlasMode::Partitioned;
    }
    cache.policy.tlas.group_size = 2;
    let source = enclosure(&ctx, &chain, &tex)?;
    let scene = source.queries(&mut cache, |id| QueryFlags {
        mask: 1,
        endpoints: id == 5,
    })?;
    for (strategy, edges, expected) in [
        (Strategy::Direct, 1, 1.),
        (Strategy::Indirect, 2, 0.5),
        (Strategy::Path, 3, 0.25),
        (Strategy::Enhanced, 3, 1.75 / 3.),
    ] {
        let settings = Settings {
            spatial_passes: 0,
            history_limit: 0,
            ..Settings::new(strategy)
        };
        let mut sampler = GpuSceneSampler::new(&d, [32, 32], settings, edges)?;
        let _job = sampler.run(
            scene,
            CameraFrame {
                view_projection: Mat4::from_scale(Vec3::new(1., 1., 0.5)),
                draws: 64,
                ..frame(0)
            },
        )?;
        let mean = sampler.read()?.iter().map(|e| e.rgb[0]).sum::<f32>() / 1024.;
        eprintln!("{strategy:?} visibility {mean:.6}, expected {expected:.6}");
        assert!((mean - expected).abs() < 0.012, "{strategy:?} mean {mean}");
    }
    Ok(())
}

// The two near triangles are open. They block the single far triangle.
// Endpoints are uniform over triangles, not over instances or meshes.
#[test]
fn gpu_allocation_and_mixed_mesh_endpoint_probability() -> Result<()> {
    use tileink::scene3d::sampling::{Adaptive, GpuBudget};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&d);
    let far = Mesh::new(&ctx, &vertices(), &[0, 1, 2])?;
    let distant = LodChain::new(&far);
    // Non-selectable slots on both sides and inside the search interval
    // must not change the primitive distribution.
    let mut source = layers(&ctx, &chain, &tex, &[0.5, -2., 4., -1., 5.])?;
    source.set(1, layer(&distant, &tex, -2.))?;
    let scene = source.queries(&mut cache, |id| QueryFlags {
        mask: 1,
        endpoints: id == 1 || id == 3,
    })?;
    assert_eq!(scene.mesh_count(), 2);
    let size = [32, 32];
    let pilot = d.upload(size, &[[0.5, 0.25, 2., 0.]; 1024])?;
    let mut budget = GpuBudget::new(&d, size)?;
    let _pilot = budget.allocate(
        Adaptive {
            min: 1,
            target: 16,
            max: 32,
            ..Adaptive::default()
        },
        &pilot,
    )?;
    let settings = Settings {
        history_limit: 0,
        spatial_passes: 0,
        ..Settings::new(Strategy::Direct)
    };
    let mut sampler = GpuSceneSampler::new(&d, size, settings, 1)?;
    let _job = sampler.run(
        scene,
        CameraFrame {
            draws: 32,
            allocation: Some(budget.texture()),
            ..frame(0)
        },
    )?;
    let result = sampler.read()?;
    let count = result.iter().map(|v| v.confidence).sum::<f32>();
    assert_eq!(count, 16. * 1024.);
    let visible = result.iter().map(|v| v.confidence * v.rgb[0]).sum::<f32>() / count;
    eprintln!("Mixed mesh visibility {visible:.6}, expected 0.666667");
    assert!((visible - 2. / 3.).abs() < 0.02);
    // Move the single eligible owner without changing the count. One
    // quad is hidden by the other. Reusing old bounds would reverse this.
    for (owner, visible) in [(3, true), (4, false)] {
        let scene = source.queries(&mut cache, |id| QueryFlags {
            mask: 1,
            endpoints: id == owner,
        })?;
        sampler.run(scene, frame(0))?.wait()?;
        let hits = sampler.read()?.iter().filter(|x| x.rgb[0] > 0.).count();
        assert_eq!(hits > 0, visible);
    }
    Ok(())
}

#[path = "sampling_query/shared.rs"]
mod shared;

#[path = "sampling_query/preparation.rs"]
mod preparation;

#[path = "sampling_query/partition.rs"]
mod partition;

#[test]
fn same_instance_nearby_face_is_not_a_self_hit_at_world_offset() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let vertices2 = [
        vertices(),
        vertices().map(|mut v| {
            v.position[2] -= 0.01;
            v
        }),
    ]
    .concat();
    let pair = Mesh::new(&ctx, &vertices2, &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4])?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let (a, b) = (LodChain::new(&pair), LodChain::new(&mesh));
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(
        &d,
        [9, 7],
        Settings {
            history_limit: 0,
            spatial_passes: 0,
            ..Settings::new(Strategy::Direct)
        },
        1,
    )?;
    for (i, x) in [0., 100_000.].into_iter().enumerate() {
        for (id, chain, z) in [(0, &a, 0.005), (1, &b, -0.25)] {
            let mut l = layer(chain, &tex, z);
            l.model.w_axis.x = x;
            source.set(id, l)?;
        }
        let v = source.queries(&mut cache, flag)?;
        sampler
            .run(
                v,
                CameraFrame {
                    view_projection: Mat4::from_translation(-Vec3::X * x),
                    draws: 64,
                    ..frame(i as u32)
                },
            )?
            .wait()?;
        assert!(sampler.read()?.iter().all(|e| e.rgb[0] == 0.), "offset {x}");
    }
    Ok(())
}

#[test]
fn large_endpoint_domain_keeps_unit_steps() {
    let n = 13_700_000u32;
    let k = 8_388_608u32;
    let threshold = n.wrapping_neg() % n;
    assert!(k >= threshold);
    // Each accepted integer residue has the same number of preimages.
    let span = (1u64 << 32) - u64::from(threshold);
    assert_eq!(span % u64::from(n), 0);
    assert_eq!((k + n) % n, k);
}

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

#[path = "sampling_query/wave.rs"]
mod wave;

#[test]
fn shared_visibility_preserves_results_and_limits_material_draws() -> Result<()> {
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
    let settings = Settings {
        history_limit: 0,
        spatial_passes: 0,
        ..Settings::new(Strategy::Direct)
    };
    let mut plain = GpuSceneSampler::new(&d, [13, 7], settings, 1)?;
    assert!(plain.detail_budget(Some(1)).is_err());
    plain.run(view, frame(0))?.wait()?;
    let expected = d.read_f32(plain.receivers().unwrap())?;
    for (packed, output, roughness, count) in [
        (false, MaterialOutput::Full, 1., 1.),
        (true, MaterialOutput::Core, 0., 4.),
        (true, MaterialOutput::Core, 0.5, 3.),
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
        let mut pass = GpuSceneSampler::with_visibility(vis, settings, 1)?;
        assert!(pass.detail_budget(Some(0)).is_err());
        pass.detail_budget(Some(1))?;
        let other = d.upload([13, 7], &[[2.; 4]; 91])?;
        assert!(
            pass.run(
                view,
                CameraFrame {
                    allocation: Some(&other),
                    ..frame(0)
                }
            )
            .is_err()
        );
        assert!(pass.receivers().is_none());
        pass.run(view, frame(0))?.wait()?;
        assert_eq!(expected, d.read_f32(pass.visibility().hits())?);
        for est in pass.read()? {
            assert_eq!(est.confidence, count);
            assert!((est.rgb[0] - 1.).abs() < 1e-5);
        }
        pass.detail_budget(None)?;
        pass.run(view, frame(1))?.wait()?;
        assert!(pass.read()?.iter().all(|v| v.confidence == 4.));
    }
    Ok(())
}
