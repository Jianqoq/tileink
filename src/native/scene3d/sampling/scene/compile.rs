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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let tiles = std::cell::OnceCell::new();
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
    let mut order = vec![0; active];
    let mut ordered = super::slots::ordered(reuse, entries, active)?;
    let paged = ordered
        .iter()
        .any(|(_, ((_, c, _, _), _, _))| c.motion_anchor.is_some());
    if paged {
        // The renderer keeps original slots first and appends additional
        // rigid pages. Keep this order even if the page population changes.
        ordered.sort_unstable_by_key(|(i, _)| *i);
    }
    for (ordinal, ((id, chain, model, material), mesh, policy)) in ordered {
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
        let geometry = mesh.exact_for(clustered)?;
        let key = (
            Rc::as_ptr(&geometry),
            pose.as_ref()
                .map_or(std::ptr::null(), |p| Rc::as_ptr(&p.image)),
        );
        let alpha = opacity.index(material);
        let slot = *slots.entry(key).or_insert_with(|| {
            let i = build.meshes.len();
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if clustered {
                geometry.account(&d.context.mega_geometry.geometry);
            }
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let pose = pose.map(|mut input| {
                if alpha != 0
                    && (mesh.uv_pattern != 0 || mesh.opacity_faces.is_some())
                    && let Some(tiles) = tiles.get_or_init(|| {
                        // Partial-alpha tiles only improve DXR and clustered traversal.
                        opacity.transparent_tiles(
                            clustered || d.context.backend() == crate::NativeBackend::Dx12,
                        )
                    })
                {
                    input.cutout = Some(crate::native::runtime::ray::opacity::Cutout {
                        tiles: Rc::clone(tiles),
                        pattern: mesh.uv_pattern,
                        faces: mesh.opacity_faces.clone(),
                    });
                }
                input
            });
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
                clas_pool: Rc::clone(&d.context.mega_geometry.clas),
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                ray_partition: mesh.ray_partition.clone(),
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                lod: mesh.lod.clone(),
                clustered,
                stride,
                previous: prior.get(&key).copied(),
                cached: if pose.is_none() {
                    d.geometry.borrow_mut().get(mesh, &geometry, clustered)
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
        // A BLAS is shared by every placement with the same immutable
        // geometry and pose. One opaque placement disqualifies the slot.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if alpha == 0
            && let Some(input) = &mut build.meshes[slot].pose
        {
            input.cutout = None;
        }
        let index = keys.len();
        if let Some(parent) = chain.motion_anchor {
            let key: &InstanceKey = keys
                .get(parent as usize)
                .ok_or_else(|| invalid("missing page anchor"))?;
            if key.anchor.is_some()
                || key.model != model
                || key.material != material
                || policy.endpoints
                || chain.stream.is_some()
            {
                return Err(invalid("invalid page motion alias"));
            }
        }
        keys.push(InstanceKey {
            anchor: chain.motion_anchor,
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
                keys[index].endpoint_or_anchor(),
                build.meshes[slot].layout(),
            ],
            a,
            b,
            c,
            keys[index].metadata(0),
        ]);
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    if has_pose && let Some(old) = reuse {
        invalidate_changed_cutouts(&mut build, old);
    }
    data[0] = [active as f32, endpoints as f32, 0., 0.];
    let (objects, patches, refits, revision) =
        super::slots::prepare(d, reuse, &keys, &mut build, data, policy, &opacity)?;
    super::top::plan(d, policy.tlas, &mut build, &keys, reuse)?;
    let map = d
        .context
        .adapter
        .acceleration(&build)
        .map_err(|e| invalid(&e.to_string()))?;
    d.geometry.borrow_mut().publish(&build, &map, &d.context);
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
    // Reprojection reads previous local positions, not old triangle IDs.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let geometry_parent = reuse
        .filter(|old| old.opacity == opacity && same_sources(old, &keys, &build.meshes))
        .map(|old| Rc::downgrade(&old.identity));
    #[cfg(feature = "metal")]
    let geometry_parent = None;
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
        host_pose_changes: Vec::new(),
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
        geometry_parent,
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
        meshes: build.meshes.into_iter().map(|m| m.geometry).collect(),
    })
}

// A rigid cut can remap vertices and split or merge mesh slots. Instance
// rows must stay in order. Posed slots must also retain the packed history
// offsets: their vertices are always stored in original bind order.
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn same_sources(old: &QueryView, keys: &[InstanceKey], meshes: &[MeshInput]) -> bool {
    let keys = &keys[..keys.partition_point(|k| k.anchor.is_none())];
    if old.transform_count() != keys.len() || !meshes.iter().any(|m| m.lod.is_some()) {
        return false;
    }
    let pose_key = |m: &MeshInput| m.pose.as_ref().map(|p| (Rc::as_ptr(&p.image), m.vertices));
    if !old
        .inputs
        .iter()
        .filter_map(pose_key)
        .eq(meshes.iter().filter_map(pose_key))
    {
        return false;
    }
    old.keys.iter().zip(keys).all(|(a, b)| {
        let prev = &old.inputs[a.slot];
        let next = &meshes[b.slot];
        a.id == b.id
            && a.policy == b.policy
            && a.material == b.material
            && a.alpha == b.alpha
            && pose_key(prev) == pose_key(next)
            && (Rc::ptr_eq(&prev.geometry, &next.geometry)
                || prev
                    .lod
                    .as_ref()
                    .zip(next.lod.as_ref())
                    .is_some_and(|(x, y)| Rc::ptr_eq(&x.origin, &y.origin)))
    })
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn invalidate_changed_cutouts(build: &mut Build, reuse: &QueryView) {
    // The same vertex stream may be rebound with different opacity. A
    // refit cannot replace the visibility mask embedded in the old BLAS.
    for mesh in &mut build.meshes {
        if let Some(pose) = &mesh.pose
            && let Some(old) = mesh.previous.and_then(|i| reuse.inputs[i].pose.as_ref())
            && old.cutout != pose.cutout
        {
            mesh.previous = None;
            mesh.refresh = true;
        }
    }
}
