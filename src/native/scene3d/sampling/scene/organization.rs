//! Translate editable logical placements to the immutable pieces eligible for
//! DXR layout changes. Anything requiring independent geometry stays native.
use super::cache::InstanceKey;
use crate::native::runtime::ray::{
    MeshInput,
    organization::{self, Bounds, Cut, Layout, Object},
};

pub(super) enum Candidate<'a> {
    Standalone,
    Static(Option<&'a [Cut]>),
}

pub(super) fn plan(
    keys: &[InstanceKey],
    meshes: &[MeshInput],
    candidates: &[Candidate<'_>],
) -> Option<Layout> {
    let mut copies = vec![0; meshes.len()];
    for key in keys {
        copies[key.slot] += 1;
    }
    let objects = keys
        .iter()
        .zip(candidates)
        .enumerate()
        .filter_map(|(slot, (key, cuts))| {
            let Candidate::Static(cuts) = *cuts else {
                return None;
            };
            let mesh = &meshes[key.slot];
            // A shared BLAS, deformed or streamed cut, or an opacity micromap
            // already has its own native lifetime. Keep its address and flags.
            (copies[key.slot] == 1
                && mesh.pose.is_none()
                && mesh.lod.is_none()
                && mesh.cutout.is_none()
                && mesh.ray_partition.is_none()
                && !key.policy.endpoints
                && key.anchor.is_none()
                && key.model.determinant() > 0.)
                .then_some(Object {
                    slot,
                    mesh: key.slot,
                    mask: key.policy.mask,
                    bounds: Bounds(mesh.local_bounds),
                    model: key.model,
                    triangles: mesh.indices / 3,
                    cuts,
                })
        });
    organization::plan(keys.iter().map(|k| k.model).collect(), objects)
}

#[test]
fn organized_dxr_preserves_hits_when_a_merged_part_moves() -> super::Result<()> {
    use super::{GpuQueries, QueryCache, QueryFlags, SamplingDevice};
    use crate::scene3d::{LodChain, Mesh, Msaa, Vertex, lifetime_tests, pbr};
    use glam::{Mat4, Vec3};

    let context = lifetime_tests::context()?;
    let device = SamplingDevice::new(&context);
    if !device.supports_ray_queries() {
        return Ok(());
    }
    let vertices = |points: &[[f32; 3]]| {
        points
            .iter()
            .map(|&position| Vertex {
                position,
                normal: [0., 0., 1.],
                uv: [position[0], position[1]],
            })
            .collect::<Vec<_>>()
    };
    let wedge = vertices(&[[0., 0., 0.], [2., 0., 1.], [0., 2., 0.]]);
    let a = Mesh::new(&context, &wedge, &[0, 1, 2])?;
    let b = Mesh::new(&context, &wedge, &[0, 1, 2])?;
    let mut patches = Vec::new();
    for x in [-20., 20.] {
        patches.extend(vertices(&[
            [x, 0., 0.],
            [x + 2., 0., 0.],
            [x + 2., 2., 0.],
            [x, 2., 0.],
        ]));
    }
    let c = Mesh::new(&context, &patches, &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4])?;
    let chains = [&a, &b, &c].map(LodChain::new);
    let (atlas, upload) = pbr::Atlas::upload(&context, [])?;
    upload.wait()?;
    let rays = device.upload(
        [5, 2],
        &[
            [0.125, 0.25, -1., 0.],
            [0.5, 0.25, -1., 0.],
            [-19., 0.25, -1., 0.],
            [20.25, 0.75, -1., 0.],
            [7.5, 0.25, -1., 0.],
            [0., 0., 1., 5.],
            [0., 0., 1., 5.],
            [0., 0., 1., 5.],
            [0., 0., 1., 5.],
            [0., 0., 1., 5.],
        ],
    )?;
    let mut query = GpuQueries::new(&device, [5, 1])?;
    let mut baseline = QueryCache::new(&device);
    let mut organized = QueryCache::new(&device);
    organized.moving = Some(rustc_hash::FxHashSet::default());
    for (x, masked) in [(0.25, false), (0.25, true), (7.25, false), (7.5, false)] {
        let mut materials: [_; 3] = std::array::from_fn(|_| pbr::Material::default());
        if masked {
            materials[1].color[3] = 0.2;
            materials[1].cutoff = Some(0.5);
        }
        let instances = std::array::from_fn::<_, 3, _>(|i| pbr::Instance {
            motion_id: i as u64 + 20,
            geometry: &chains[i],
            model: if i == 1 {
                Mat4::from_translation(Vec3::new(x, 0., -0.125))
            } else {
                Mat4::IDENTITY
            },
            material: i,
        });
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let flags = |_| QueryFlags::default();
        let reference = scene.queries(&mut baseline, flags)?;
        query.run(reference, &rays, 255)?.wait()?;
        let expected = device.read_f32(query.texture())?;
        let candidate = scene.queries(&mut organized, flags)?;
        let native = candidate.map.native.organization().unwrap();
        assert_eq!(native.owned[1], x == 0.25);
        assert_eq!(
            native.groups.iter().filter(|g| g.parts.len() == 2).count(),
            usize::from(x == 0.25)
        );
        assert_eq!(
            native
                .groups
                .iter()
                .filter(|g| g.parts.iter().any(|p| p.slot == 2))
                .count(),
            2
        );
        if x == 7.5 {
            assert_eq!(candidate.stats.mesh_builds, 0);
            assert!(candidate.stats.top_reused);
        }
        query.run(candidate, &rays, 255)?.wait()?;
        let actual = device.read_f32(query.texture())?;
        for (a, b) in actual.iter().zip(&expected) {
            assert!(
                a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5),
                "{a:?} {b:?}"
            );
        }
        assert_eq!(&actual[3][..2], &[3., 4.]);
        if masked {
            assert_eq!(actual[1][0], 1.);
        } else if x == 0.25 {
            assert_eq!(actual[1][0], 2.);
        }
    }
    Ok(())
}
