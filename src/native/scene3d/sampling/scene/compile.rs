//! Structural compilation preserves surviving hit slots and resident mesh allocations.
use super::super::super::{Vertex, pbr};
use super::{
    EXACT, QueryFlags, QueryView, Result, SamplingDevice,
    cache::{Entry, InstanceKey},
    invalid,
    opacity::Opacity,
};
use crate::native::runtime::ray::{Build, MeshInput, PoseInput};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub(super) fn compile<'a>(
    d: &SamplingDevice,
    reuse: Option<&QueryView>,
    entries: impl Iterator<Item = (Entry<'a>, &'a super::super::super::Mesh, QueryFlags)>,
    active: usize,
    policy: super::BuildPolicy,
    opacity: Opacity,
    geometry_mode: super::RayGeometry,
) -> Result<QueryView> {
    let clustered = geometry_mode == super::RayGeometry::RtxMegaGeometry;
    let prior = reuse
        .into_iter()
        .flat_map(|v| v.inputs.iter().enumerate().map(|(i, g)| (g.identity(), i)))
        .collect::<HashMap<_, _>>();
    let mut build = Build {
        resident: false,
        rebuild_meshes: false,
        partition: None,
        reuse: reuse.map(|v| v.map.clone()),
        meshes: vec![],
        instances: Vec::with_capacity(active),
        count: active,
        refit: false,
    };
    let mut slots = HashMap::new();
    let mut has_pose = false;
    let mut tangent_pose = false;
    let mut keys = Vec::with_capacity(active);
    let mut seen = HashSet::with_capacity(active);
    let mut data = Vec::with_capacity(1 + 5 * active);
    data.push([0.; 4]);
    let mut endpoints = 0u32;
    let mut endpoint_slots = [u32::MAX, 0];
    let mut order = vec![0; active];
    for (ordinal, ((id, chain, model, material), mesh, policy)) in
        super::slots::ordered(reuse, entries, active)?
    {
        order[ordinal] = keys.len();
        if !seen.insert(id) {
            return Err(invalid("duplicate query instance ID"));
        }
        // Traversal ignores zero-area triangles and preserves primitive IDs.
        // An endpoint domain, however, must never draw an undefined normal.
        if mesh.usable_faces == 0
            || (policy.endpoints && mesh.usable_faces != mesh.count as usize / 3)
        {
            return Err(invalid("degenerate query triangles"));
        }
        let pose = chain.stream.map(|s| PoseInput {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            cutout: None,
            image: Rc::clone(&s.image.state),
            bounds: Rc::clone(&s.bounds),
            version: s.image.state.content_version.get(),
            size: s.image.size,
        });
        if pose.as_ref().is_some_and(|p| !p.image.initialized.get()) {
            return Err(invalid("query pose has not been evaluated"));
        }
        if !d.context.shares_device(&mesh.context) {
            return Err(invalid("foreign scene geometry"));
        }
        super::update::validate(model)?;
        let [a, b, c, _] = model.transpose().to_cols_array_2d();
        let count = mesh.count / 3;
        if count as usize > EXACT {
            return Err(invalid("query ID exceeds exact range"));
        }
        if policy.endpoints {
            let slot = keys.len() as u32;
            endpoint_slots[0] = endpoint_slots[0].min(slot);
            endpoint_slots[1] = slot;
            endpoints += count;
            if endpoints as usize > EXACT {
                return Err(invalid("too many endpoint triangles"));
            }
        }
        let stride = (size_of::<Vertex>()
            + if mesh.extended {
                size_of::<pbr::Attributes>()
            } else {
                0
            }) as u32;
        let geometry = mesh.exact()?;
        let key = (
            Rc::as_ptr(&geometry),
            pose.as_ref()
                .map_or(std::ptr::null(), |p| Rc::as_ptr(&p.image)),
        );
        let slot = *slots.entry(key).or_insert_with(|| {
            let i = build.meshes.len();
            if let Some(input) = &pose {
                has_pose = true;
                tangent_pose |= input.stride() != 32;
            }
            build.meshes.push(MeshInput {
                geometry: Rc::clone(&geometry),
                vertices: mesh.vertices as u32,
                indices: mesh.count,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                primitive_id: mesh.primitive_id,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                cluster_width: mesh.cluster_width,
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                ray_partition: mesh.ray_partition.clone(),
                clustered,
                stride,
                previous: prior.get(&key).copied(),
                cached: if pose.is_none() {
                    d.geometry.borrow_mut().get(&geometry, clustered)
                } else {
                    None
                },
                compact: None,
                refresh: pose.is_some()
                    && prior
                        .get(&key)
                        .and_then(|&idx| reuse?.inputs[idx].pose.as_ref())
                        .is_none_or(PoseInput::changed),
                pose,
            });
            i
        });
        let index = keys.len();
        let alpha = opacity.index(material);
        keys.push(InstanceKey {
            material,
            alpha,
            uv_pattern: mesh.uv_pattern,
            limit: endpoints,
            id,
            slot,
            model,
            policy,
        });
        build.instances.push(keys[index].placement(index));
        data.extend([
            [
                slot as f32,
                count as f32,
                endpoints as f32,
                build.meshes[slot].layout(),
            ],
            a,
            b,
            c,
            keys[index].metadata(0),
        ]);
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    configure_cutouts(&mut build, &keys, &opacity, reuse);
    data[0] = [active as f32, endpoints as f32, 0., 0.];
    let (objects, patches, refits, revision) =
        super::slots::prepare(d, reuse, &keys, &mut build, data, policy, &opacity)?;
    super::top::plan(d, policy.tlas, &mut build, &keys, reuse)?;
    let map = d
        .context
        .adapter
        .acceleration(&build)
        .map_err(|e| invalid(&e.to_string()))?;
    d.geometry.borrow_mut().publish(&build, &map);
    let stats =
        super::SceneStats::prepared(&map, &build, patches.iter().map(|(_, v)| v.len()).sum());
    let inputs = build
        .meshes
        .iter()
        .enumerate()
        .map(|(i, m)| MeshInput {
            previous: Some(i),
            cached: None,
            refresh: false,
            ..m.clone()
        })
        .collect();
    let mut references = vec![0; build.meshes.len()];
    let mut endpoint_meshes = vec![false; build.meshes.len()];
    let mut irregular_masks = 0;
    for key in &keys {
        irregular_masks += usize::from(key.irregular_mask(d.context.backend()));
        references[key.slot] += 1;
        endpoint_meshes[key.slot] |= key.policy.endpoints;
    }
    let linear = order.iter().copied().eq(0..active);
    Ok(QueryView {
        // Geometry slots keep their vertex layout through refits and pose changes.
        compact_poses: has_pose && !tangent_pose,
        extended: build
            .meshes
            .iter()
            .any(|m| m.stride as usize > size_of::<Vertex>()),
        irregular_masks,
        material_count: usize::MAX,
        motion: None,
        turnover: if build.refit {
            reuse
                .map_or(0, |v| v.turnover)
                .saturating_add(build.instances.len())
        } else {
            0
        },
        linear,
        ids: seen,
        references,
        endpoint_meshes,
        identity: Rc::new(()),
        parent: None,
        geometry_parent: None,
        opacity,
        allocation: (policy.growth, policy.min_capacity, policy.tlas),
        pages: Vec::new(),
        map,
        objects,
        inputs,
        stats,
        patches,
        refits: if build.refit { refits } else { 0 },
        revision,
        order,
        keys,
        endpoints,
        endpoint_slots,
        meshes: build.meshes.into_iter().map(|m| m.geometry).collect(),
    })
}

// Micromaps are part of the BLAS, so all placements must agree. Only
// posed geometry has private BLAS storage independent of the static cache.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn configure_cutouts(
    build: &mut Build,
    keys: &[InstanceKey],
    opacity: &Opacity,
    reuse: Option<&QueryView>,
) {
    use crate::native::runtime::ray::opacity::Cutout;
    if let Some(tiles) = opacity.transparent_tiles() {
        let mut patterns = vec![u32::MAX; build.meshes.len()];
        for key in keys {
            let p = &mut patterns[key.slot];
            if key.alpha == 0 || (*p != u32::MAX && *p != key.uv_pattern) {
                *p = 0;
            } else {
                *p = key.uv_pattern;
            }
        }
        for (mesh, pattern) in build.meshes.iter_mut().zip(patterns) {
            if let Some(pose) = &mut mesh.pose
                && pattern != 0
                && pattern != u32::MAX
            {
                pose.cutout = Some(Cutout {
                    tiles: Rc::clone(&tiles),
                    pattern,
                });
            }
        }
    }
    // The same vertex stream may be rebound with different opacity. A
    // refit cannot replace the visibility mask embedded in the old BLAS.
    for mesh in &mut build.meshes {
        if let Some(pose) = &mesh.pose
            && let Some(old) = mesh.previous.and_then(|i| reuse?.inputs[i].pose.as_ref())
            && old.cutout != pose.cutout
        {
            mesh.previous = None;
            mesh.refresh = true;
        }
    }
}
