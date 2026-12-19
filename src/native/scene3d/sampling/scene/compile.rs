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
) -> Result<QueryView> {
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
            image: Rc::clone(&s.image.state),
            bounds: Rc::clone(&s.bounds),
            version: s.image.state.content_version.get(),
            rows: s.image.size[1],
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
            build.meshes.push(MeshInput {
                geometry: Rc::clone(&geometry),
                vertices: mesh.vertices as u32,
                indices: mesh.count,
                stride,
                previous: prior.get(&key).copied(),
                cached: if pose.is_none() {
                    d.geometry.borrow_mut().get(&geometry)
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
            [
                0.,
                f32::from_bits(alpha),
                f32::from_bits(material as u32),
                0.,
            ],
        ]);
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
    for key in &keys {
        references[key.slot] += 1;
        endpoint_meshes[key.slot] |= key.policy.endpoints;
    }
    let linear = order.iter().copied().eq(0..active);
    Ok(QueryView {
        // Geometry slots keep their vertex layout through refits and pose changes.
        extended: build
            .meshes
            .iter()
            .any(|m| m.stride as usize > size_of::<Vertex>()),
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
