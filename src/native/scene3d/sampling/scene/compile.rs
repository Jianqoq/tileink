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
use rustc_hash::FxHashMap;
use std::{collections::HashSet, rc::Rc};

pub(super) fn compile<'a>(
    cache: &QueryCache,
    entries: impl Iterator<Item = (Entry<'a>, &'a super::super::super::Mesh, QueryFlags)> + Clone,
    active: usize,
    paged: bool,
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
    let native_reuse = history.filter(|v| v.map.groups.is_none());
    let reuse = native_reuse.filter(|v| !v.map.organized());
    let clustered = cache.geometry == super::RayGeometry::RtxMegaGeometry;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let tiles = std::cell::OnceCell::new();
    let prior = history
        .into_iter()
        .flat_map(|v| v.inputs.iter().enumerate().map(|(i, g)| (g.identity(), i)))
        .collect::<FxHashMap<_, _>>();
    let mut build = Build {
        #[cfg(feature = "dx12")]
        organization: None,
        groups: None,
        resident: false,
        rebuild_meshes: false,
        partition: None,
        reuse: native_reuse.map(|v| v.map.clone()),
        meshes: vec![],
        instances: Vec::with_capacity(active),
        count: active,
        refit: false,
    };
    let mut slots = FxHashMap::default();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut uv_slots =
        (opacity.block_cutouts || opacity.point_cutouts()).then(std::collections::BTreeMap::new);
    // An index buffer shared by several LODs can be a member of different
    // compound BLAS. Keep one slot per leading cut, sharing the underlying
    // geometry, pose staging and history in all cases.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let group_cuts = cache.group_poses && reuse.is_none() && !clustered && opacity.rows.is_empty();
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut lead = None;
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mut motion_history = history;
    let mut has_pose = false;
    let mut tangent_pose = false;
    let mut keys = Vec::with_capacity(active);
    let mut seen = HashSet::with_capacity(active);
    let mut endpoints = 0u32;
    let mut order = vec![0; active];
    #[cfg(feature = "dx12")]
    let mut candidates = (cache.moving.is_some()
        && !paged
        && !clustered
        && policy.tlas.mode == super::TlasMode::Standard)
        .then(|| Vec::with_capacity(active));
    // Page aliases use the source ordinal as their motion anchor. Their input
    // is already in the required order, even when pages are added or evicted.
    let ordered = if paged {
        Vec::new()
    } else {
        super::slots::ordered(native_reuse, entries.clone(), active)?
    };
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let siblings = if group_cuts && !paged && policy.tlas.mode == super::TlasMode::Standard {
        super::pose_groups::overlap::anchors(&ordered)
    } else {
        Vec::new()
    };
    // Full-resolution sources and packed rigid cuts are immutable
    // units. Their pages cannot be refreshed separately, so let the
    // driver optimize one triangle BLAS across the whole unit. Geometry
    // index zero preserves the CLAS primitive-base convention.
    // A fixed cluster input or pose guarantees at least one native CLAS
    // across LOD changes. Never depend on a transient page being visible:
    // doing so would rebuild the same full mesh on each LOD transition.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mixed = clustered
        && entries
            .clone()
            .any(|((_, chain, _, _), m, _)| m.lod.is_none() || chain.stream.is_some());
    // Avoid staging a second full copy of the placements for a paged scene.
    let direct = paged.then(|| entries.enumerate()).into_iter().flatten();
    for (ordinal, ((id, chain, model, material), mesh, policy)) in ordered.into_iter().chain(direct)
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
        // A caller may rotate GPU streams while keeping one bind mesh.
        // Validate the declared predecessor against the last submission,
        // independently of BLAS reuse. Never infer continuity from count
        // or version alone. D111 in docs/native/research-credits.md.
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(current) = chain.stream {
            motion_history = motion_history.filter(|old| {
                old.keys
                    .get(keys.len())
                    .and_then(|k| old.inputs[k.slot].pose.as_ref())
                    .is_some_and(|p| {
                        Rc::ptr_eq(&p.source, &current.storage)
                            || chain.previous.is_some_and(|prior| {
                                Rc::ptr_eq(&p.source, &prior.storage) && !p.changed()
                            })
                    })
            });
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
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        let clustered = clustered
            && !(mixed
                && pose.is_none()
                && (mesh.lod_source().is_some()
                    || mesh.lod.as_ref().is_some_and(|lod| lod.packed)));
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
                // Extended attribute charts are created only after proving
                // that every vertex alpha is exactly one.
                && (!mesh.extended || test.point_mask())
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
                emitter_bounds: mesh.emitter_bounds.clone(),
                #[cfg(feature = "dx12")]
                closed_box_faces: mesh.closed_box_faces,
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
                previous: native_reuse.and_then(|old| {
                    prior
                        .get(&key)
                        .copied()
                        .filter(|&n| old.inputs[n].clustered == clustered && !old.map.owns_mesh(n))
                }),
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
                        .and_then(|&idx| native_reuse?.inputs[idx].pose.as_ref())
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
                && (!mesh.extended || !opacity.block_cutouts)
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
        #[cfg(feature = "dx12")]
        if let Some(candidates) = &mut candidates {
            let eligible = chain.levels.is_empty()
                && mesh.lod_source().is_none()
                && cache
                    .moving
                    .as_ref()
                    .is_none_or(|moving| !moving.contains(&id));
            candidates.push(if eligible {
                super::organization::Candidate::Static(mesh.ray_cuts.as_deref())
            } else {
                super::organization::Candidate::Standalone
            });
        }
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let mesh_slots = (reuse.is_some() && !has_pose && build.meshes.iter().any(|m| m.lod.is_some()))
        .then(|| {
            // BLAS addresses can survive a new cut. Keep the mesh index used
            // by the object and opacity tables stable as well.
            let slots = super::slots::keep_mesh_slots(&mut build.meshes, |m| m.previous);
            if let Some(uv) = &mut uv_slots {
                *uv = std::mem::take(uv)
                    .into_iter()
                    .map(|(i, v)| (slots[i], v))
                    .collect();
            }
            slots
        });
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    let opacity = {
        invalidate_changed_cutouts(&mut build, native_reuse);
        let mut opacity = opacity;
        if let Some(bindings) = uv_slots {
            opacity.bind_uvs(bindings);
        }
        opacity
    };
    for (index, key) in keys.iter_mut().enumerate() {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(slots) = &mesh_slots {
            key.slot = slots[key.slot];
        }
        build.instances.push(key.placement(index));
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
    }
    #[cfg(feature = "dx12")]
    if let Some(cuts) = candidates.filter(|_| build.groups.is_none()) {
        build.organization = super::organization::plan(&keys, &build.meshes, &cuts).map(Rc::new);
    }
    #[cfg(feature = "dx12")]
    let reuse = reuse.filter(|_| build.organization.is_none());
    let (objects, patches, refits, revision) =
        super::slots::prepare(d, reuse, &keys, &mut build, endpoints, policy, &opacity)?;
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
    let geometry_parent = motion_history
        .filter(|old| old.opacity == opacity && same_sources(old, &keys, &build.meshes))
        .map(|old| Rc::downgrade(&old.identity));
    #[cfg(feature = "metal")]
    let geometry_parent = None;
    let identity = Rc::new(());
    let extended = build
        .meshes
        .iter()
        .any(|m| m.stride as usize > size_of::<Vertex>());
    debug_assert_eq!(clustered, build.meshes.iter().any(|m| m.clustered));
    Ok(QueryView {
        geometry: cache.geometry,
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
        stream_slots: cache.stream_slots,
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
        streamed_rows: None,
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
    if old.transform_count() != keys.len()
        || (!old.map.organized() && !meshes.iter().any(|m| m.lod.is_some() || m.pose.is_some()))
    {
        return false;
    }
    // pose_ranges deduplicates streams. A shared stream splitting into
    // two destinations (or vice versa) changes offsets even with a valid
    // predecessor for each instance. Validate every address before reuse.
    let pose_key = |m: &MeshInput| m.pose.as_ref().map(|p| (Rc::as_ptr(&p.source), m.vertices));
    let packed = |inputs: &[MeshInput]| {
        let mut starts = FxHashMap::default();
        let mut end = 0u64;
        for key in inputs.iter().filter_map(pose_key) {
            starts.entry(key).or_insert_with(|| {
                let begin = end;
                end += u64::from(key.1);
                begin
            });
        }
        starts
    };
    let before = packed(&old.inputs);
    let after = packed(meshes);
    old.keys.iter().zip(keys).all(|(a, b)| {
        let prev = &old.inputs[a.slot];
        let next = &meshes[b.slot];
        a.id == b.id
            && a.policy == b.policy
            && a.material == b.material
            && a.alpha == b.alpha
            && pose_key(prev).map(|k| (before[&k], k.1)) == pose_key(next).map(|k| (after[&k], k.1))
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
