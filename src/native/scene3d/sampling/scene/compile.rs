//! Structural compilation preserves surviving hit slots and resident mesh allocations.
use super::super::super::{Vertex, pbr};
use super::{
    EXACT, QueryCache, QueryFlags, QueryView, Result,
    cache::{Entry, InstanceKey},
    invalid,
    opacity::Opacity,
};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use crate::native::runtime::ray::opacity::{Corners, Cutout, charts::Indexed};
use crate::native::runtime::ray::{Build, MeshInput, PoseInput};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub(super) fn compile<'a>(
    cache: &QueryCache,
    entries: impl Iterator<Item = (Entry<'a>, &'a super::super::super::Mesh, QueryFlags)>,
    active: usize,
    opacity: Opacity,
) -> Result<QueryView> {
    let d = &cache.device;
    let policy = cache.policy;
    // Structural edits can separate formerly coincident parts. Never
    // import a compound BLAS as a single mesh, even at equal capacity.
    let history = cache
        .view
        .as_ref()
        .filter(|v| v.motion.is_none() && v.map.built.get());
    let reuse = history.filter(|v| v.map.groups.is_none());
    let clustered = cache.geometry == super::RayGeometry::RtxMegaGeometry;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let tiles = std::cell::OnceCell::new();
    let prior = history
        .into_iter()
        .flat_map(|v| v.inputs.iter().enumerate().map(|(i, g)| (g.identity(), i)))
        .collect::<HashMap<_, _>>();
    let mut build = Build {
        groups: None,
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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut uv_slots = opacity.block_cutouts.then(std::collections::BTreeMap::new);
    // An index buffer shared by several LODs can be a member of different
    // compound BLAS. Keep one slot per leading cut, sharing the underlying
    // geometry, pose staging and history in all cases.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let group_cuts = cache.group_poses && reuse.is_none() && !clustered && opacity.rows.is_empty();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut lead = None;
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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let siblings = if group_cuts && !paged && policy.tlas.mode == super::TlasMode::Standard {
        super::pose_groups::overlap::anchors(&ordered)
    } else {
        Vec::new()
    };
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
            source: Rc::clone(&s.storage),
            bounds: Rc::clone(&s.bounds),
            version: s.storage.version.get(),
            pending_refit: false,
            refit_age: None,
            size: s.storage.size,
        });
        if pose.as_ref().is_some_and(|p| p.bounds.get().is_none()) {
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
                .map_or(std::ptr::null(), |p| Rc::as_ptr(&p.source)),
        );
        let alpha = opacity.index(material);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let grouped = group_cuts && mesh.lod.is_some() && pose.is_some() && !policy.endpoints;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let leading_cut = if grouped
            && keys
                .last()
                .is_some_and(|k: &InstanceKey| k.model == model && k.policy == policy)
        {
            lead
        } else {
            None
        };
        #[cfg(feature = "metal")]
        let anchor = None::<usize>;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let anchor = (
            leading_cut,
            siblings.get(keys.len()).copied().unwrap_or_default(),
        );
        let slot = *slots.entry((key, anchor)).or_insert_with(|| {
            let i = build.meshes.len();
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            if clustered {
                geometry.account(&d.context.mega_geometry.geometry);
            }
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            let cutout = if pose.is_some() {
                if alpha != 0
                    && (mesh.uv_pattern != 0 || mesh.opacity_faces.is_some())
                    && let Some(tiles) = tiles.get_or_init(|| {
                        // Partial-alpha tiles only improve DXR and clustered traversal.
                        opacity.transparent_tiles(
                            clustered || d.context.backend() == crate::NativeBackend::Dx12,
                        )
                    })
                {
                    Some(Cutout::Corners(Corners {
                        tiles: Rc::clone(tiles),
                        pattern: mesh.uv_pattern,
                        faces: mesh.opacity_faces.clone(),
                    }))
                } else {
                    None
                }
            } else if !clustered
                && mesh.lod.is_none()
                && let Some(charts) = &mesh.opacity_charts
                && charts.map_eligible
                && let Some(test) = opacity.block_test(alpha)
            {
                Some(Cutout::Indexed(Indexed {
                    charts: Rc::clone(charts),
                    test: test.clone(),
                }))
            } else {
                None
            };
            if let Some(input) = &pose {
                has_pose = true;
                tangent_pose |= input.stride() != 32;
            }
            build.meshes.push(MeshInput {
                local_bounds: mesh.bounds.extents().map(glam::Vec3::from),
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                cutout,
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
                previous: reuse.and_then(|_| prior.get(&key).copied()),
                cached: if pose.is_none() {
                    // A new set of compound posed BLAS needs a new top
                    // layout. Keep the unchanged static BLAS, even when
                    // larger than the detached geometry cache budget.
                    #[cfg(any(feature = "dx12", feature = "vulkan"))]
                    let pinned = history.filter(|v| v.map.groups.is_some()).and_then(|old| {
                        let slot = *prior.get(&key)?;
                        let m = &old.inputs[slot];
                        (m.pose.is_none()
                            && m.cutout.is_none()
                            && m.clustered == clustered
                            && old.map.groups.as_ref()?.widths[slot] == 1)
                            .then(|| Rc::clone(&old.map.native.bottom[slot]))
                    });
                    #[cfg(feature = "metal")]
                    let pinned = None;
                    pinned.or_else(|| d.geometry.borrow_mut().get(mesh, &geometry, clustered))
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
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            lead = grouped.then_some(leading_cut.unwrap_or(slot));
        }
        // The fast UV lookup replaces vertex fetches for all candidates.
        // It may only cover immutable primary UVs in original face order.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if alpha != 0
            && let Some(bindings) = &mut uv_slots
        {
            if build.meshes[slot].pose.is_none()
                && mesh.lod.is_none()
                && let Some(charts) = &mesh.opacity_charts
            {
                bindings.insert(slot, charts);
            } else {
                uv_slots = None;
            }
        }
        // A BLAS is shared by every placement with the same immutable
        // geometry and pose. One opaque placement disqualifies the slot.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(cutout) = &build.meshes[slot].cutout
            && match cutout {
                Cutout::Corners(_) => alpha == 0,
                Cutout::Indexed(indexed) => opacity.block_test(alpha) != Some(&indexed.test),
            }
        {
            build.meshes[slot].cutout = None;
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
            [0.; 4],
        ]);
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let opacity = {
        invalidate_changed_cutouts(&mut build, reuse);
        let mut opacity = opacity;
        if let Some(bindings) = uv_slots {
            opacity.bind_uvs(bindings);
        }
        opacity
    };
    for (key, row) in keys.iter().zip(data[1..].as_chunks_mut::<5>().0) {
        row[4] = key.metadata(0, &opacity);
    }
    // Build the physical placement map before serializing the object table.
    // Compound runs exclude endpoint proposals and virtual page aliases.
    if cache.group_poses
        && reuse.is_none()
        && has_pose
        && !clustered
        && opacity.rows.is_empty()
        && policy.tlas.mode == super::TlasMode::Standard
    {
        build.groups = super::pose_groups::plan(&build, &keys);
        if let Some(groups) = &build.groups {
            for (index, row) in data[1..].as_chunks_mut::<5>().0.iter_mut().enumerate() {
                row[0][2] = groups.motion_alias(index);
            }
        }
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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut static_rows = Vec::new();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let collect = cache.group_poses && has_pose && !clustered && build.partition.is_none();
    let mut endpoint_meshes = vec![false; build.meshes.len()];
    let mut irregular_masks = 0;
    for (index, key) in keys.iter().enumerate() {
        #[cfg(feature = "metal")]
        let _ = index;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if collect
            && references[key.slot] == 0
            && build.meshes[key.slot].pose.is_none()
            && build.meshes[key.slot].cached.is_none()
            && build.meshes[key.slot].previous.is_none()
        {
            static_rows.push((key.slot, index));
        }
        irregular_masks += usize::from(key.irregular_mask(d.context.backend()));
        references[key.slot] += 1;
        endpoint_meshes[key.slot] |= key.policy.endpoints;
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    static_rows.retain(|&(slot, index)| {
        references[slot] == 1 && (index != 0 || build.groups.is_some() || build.count == keys.len())
    });
    let linear = order.iter().copied().eq(0..active);
    // Reprojection reads previous local positions, not old triangle IDs.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let geometry_parent = history
        .filter(|old| old.opacity == opacity && same_sources(old, &keys, &build.meshes))
        .map(|old| Rc::downgrade(&old.identity));
    #[cfg(feature = "metal")]
    let geometry_parent = None;
    let identity = Rc::new(());
    let extended = build
        .meshes
        .iter()
        .any(|m| m.stride as usize > size_of::<Vertex>());
    Ok(QueryView {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        maintenance: super::maintenance::Maintenance::new(
            &build,
            cache.monitor_poses
                && has_pose
                && !clustered
                && build.partition.is_none()
                && endpoints == 0
                && policy.pose_top_refits.is_some()
                && policy.max_refits > 0,
        ),
        // Geometry slots keep their vertex layout through refits and pose changes.
        vertex_fetch: if extended || tangent_pose {
            super::VertexFetch::General
        } else if has_pose {
            super::VertexFetch::Mixed32
        } else {
            super::VertexFetch::Rigid32
        },
        extended,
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
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        static_rows,
        references,
        endpoint_meshes,
        transform_revision: Rc::downgrade(&identity),
        identity,
        parent: None,
        geometry_parent,
        opacity,
        allocation: (policy.growth, policy.min_capacity, policy.tlas),
        pages: Vec::new(),
        map,
        objects,
        inputs,
        stats,
        pending: super::update::Pending::Rows(patches),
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
    let pose_key = |m: &MeshInput| m.pose.as_ref().map(|p| (Rc::as_ptr(&p.source), m.vertices));
    let packed = |inputs: &[MeshInput]| {
        let mut seen = rustc_hash::FxHashSet::default();
        inputs
            .iter()
            .filter_map(pose_key)
            .filter(|&id| seen.insert(id))
            .collect::<Vec<_>>()
    };
    if packed(&old.inputs) != packed(meshes) {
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
fn invalidate_changed_cutouts(build: &mut Build, reuse: Option<&QueryView>) {
    // The same vertex stream may be rebound with different opacity. A
    // refit cannot replace the visibility mask embedded in the old BLAS.
    for mesh in &mut build.meshes {
        if mesh.cutout.is_some() {
            mesh.cached = None;
        }
        if let Some(old) = mesh
            .previous
            .and_then(|i| reuse.map(|view| &view.inputs[i]))
            && old.cutout != mesh.cutout
        {
            mesh.previous = None;
            mesh.refresh = mesh.pose.is_some();
        }
    }
}
