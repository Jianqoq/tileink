//! One compilation path for persistent scenes and borrowed material draws.
//! A failed update leaves the last valid view and all in-flight jobs intact.
use super::super::super::{LodChain, Scene3D, pbr};
use super::opacity::Opacity;
use super::{EXACT, QueryView, Result, SamplingDevice, invalid};
use crate::native::runtime::ray::{MeshInput, PoseGroups, PoseInput};
use glam::Mat4;
use std::rc::Rc;

/// Query-only policy. Returning mask zero skips an instance entirely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryFlags {
    pub mask: u8,
    pub endpoints: bool,
}
impl Default for QueryFlags {
    fn default() -> Self {
        Self {
            mask: 255,
            endpoints: false,
        }
    }
}

pub(super) type Entry<'a> = (u64, &'a LodChain<'a>, Mat4, usize);

/// Cache key for one active placement, in hit ID order. Appearance and
/// raster LOD are deliberately absent: neither affects triangle queries.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct InstanceKey {
    pub(super) id: u64,
    pub(super) slot: usize,
    pub(super) model: Mat4,
    pub(super) policy: QueryFlags,
    pub(super) limit: u32,
    pub(super) anchor: Option<u32>,
    pub(super) alpha: u32,
    pub(super) uv_pattern: u32,
    pub(super) material: usize,
}

impl InstanceKey {
    // A page is only created for non-emissive PBR draws, never as an
    // endpoint proposal. The negative domain is a one-based motion alias.
    pub(super) fn endpoint_or_anchor(&self) -> f32 {
        self.anchor
            .map_or(self.limit as f32, |id| -((id + 1) as f32))
    }
    pub(super) fn opacity_corners(&self) -> Option<u32> {
        (self.alpha != 0).then_some(self.uv_pattern & 0x00ff_ffff)
    }

    pub(super) fn irregular_mask(&self, backend: crate::NativeBackend) -> bool {
        // DXR has 24 bits for four UV triangles. Zero means no cutout in
        // the inline shader, so a valid all-zero pattern needs the UV buffer.
        if backend == crate::NativeBackend::Dx12 {
            self.opacity_corners() == Some(0)
        } else {
            self.alpha != 0 && self.uv_pattern == 0
        }
    }

    // Serialize only the rows a submission actually needs. Topology edits and
    // ordinary transform updates share the same shader layout and motion IDs.
    pub(super) fn object_rows(
        &self,
        input: &MeshInput,
        groups: Option<&PoseGroups>,
        index: usize,
        revision: u32,
        opacity: &Opacity,
    ) -> [[f32; 4]; 5] {
        let [a, b, c, _] = self.model.transpose().to_cols_array_2d();
        [
            [
                self.slot as f32,
                (input.indices / 3) as f32,
                groups.map_or_else(|| self.endpoint_or_anchor(), |g| g.motion_alias(index)),
                input.layout(),
            ],
            a,
            b,
            c,
            self.metadata(revision, opacity),
        ]
    }
    fn metadata(&self, revision: u32, opacity: &Opacity) -> [f32; 4] {
        // The alpha record offset is bounded by the texture size. Reserve
        // its high bit for shadow queries without changing the OMM index.
        let skip = opacity
            .excluded
            .get(self.material)
            .copied()
            .unwrap_or(false);
        [
            f32::from_bits(revision),
            f32::from_bits(self.alpha | (u32::from(skip) << 31)),
            f32::from_bits(self.material as u32),
            f32::from_bits(opacity.uv_word(self.slot, self.uv_pattern)),
        ]
    }
}

/// Derived acceleration data and a reusable scratch array for the policy callback.
pub struct QueryCache {
    pub(super) view: Option<QueryView>,
    pub(in crate::native::scene3d) device: SamplingDevice,
    policies: Vec<QueryFlags>,
    pub(super) cursor: Option<(std::rc::Weak<()>, u64)>,
    pub(super) edits: Vec<(usize, InstanceKey)>,
    pub(super) geometry: super::RayGeometry,
    pub(in crate::native::scene3d) group_poses: bool,
    #[cfg(feature = "dx12")]
    pub(super) moving: Option<rustc_hash::FxHashSet<u64>>,
    pub(in crate::native::scene3d) stream_rigid: bool,
    pub(in crate::native::scene3d) stream_slots: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) monitor_poses: bool,
    pub policy: super::BuildPolicy,
    /// Binary visibility threshold for BLEND materials. MASK uses the asset cutoff.
    pub blend_cutoff: f32,
    pub lod: Option<super::RayLod>,
}

impl Scene3D<'_> {
    /// Borrow the same instance IDs, transforms and original meshes as drawing.
    /// # Errors
    /// Invalid, empty, foreign or unsupported geometry, or device allocation failure.
    pub fn queries<'s>(
        &'s self,
        cache: &'s mut QueryCache,
        flags: impl Fn(u64) -> QueryFlags,
    ) -> Result<&'s QueryView> {
        cache.prepare(
            self.entries
                .iter()
                .map(|(&id, i)| (id, i.geometry, i.model, 0)),
            Opacity::default(),
            1,
            flags,
        )
    }
}
impl pbr::Scene<'_> {
    /// Use the material draw list directly. A motion ID identifies the same
    /// instance across rasterization, camera queries and frame history.
    /// # Errors
    /// Requires unique motion IDs and supported geometry on the cache device.
    pub fn queries<'s>(
        &'s self,
        cache: &'s mut QueryCache,
        flags: impl Fn(u64) -> QueryFlags,
    ) -> Result<&'s QueryView> {
        self.prepare_queries(cache, flags, false)
    }

    // The renderer owns all eight mask bits here. Public queries retain
    // the caller's mask, including user-defined visibility groups.
    pub(in crate::native::scene3d) fn transport_queries<'s>(
        &'s self,
        cache: &'s mut QueryCache,
    ) -> Result<&'s QueryView> {
        self.prepare_queries(cache, |_| QueryFlags::default(), true)
    }

    fn prepare_queries<'s>(
        &'s self,
        cache: &'s mut QueryCache,
        flags: impl Fn(u64) -> QueryFlags,
        transport: bool,
    ) -> Result<&'s QueryView> {
        cache.prepare(
            self.instances
                .iter()
                .map(|i| (i.motion_id, i.geometry, i.model, i.material)),
            Opacity::new(self, cache.blend_cutoff, transport)?,
            self.materials.len(),
            flags,
        )
    }
}

impl QueryCache {
    #[must_use]
    pub fn new(device: &SamplingDevice) -> Self {
        Self {
            device: device.clone(),
            view: None,
            policies: vec![],
            cursor: None,
            edits: vec![],
            geometry: super::RayGeometry::Tileink,
            group_poses: false,
            #[cfg(feature = "dx12")]
            moving: None,
            stream_rigid: false,
            stream_slots: 0,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            monitor_poses: false,
            policy: super::BuildPolicy::default(),
            lod: None,
            blend_cutoff: 0.5,
        }
    }

    pub(in crate::native::scene3d) const fn current_view(&self) -> Option<&QueryView> {
        self.view.as_ref()
    }

    /// Prime an immutable page on the same queue. A private one-entry view
    /// publishes only the BLAS through the mesh's lease, never the live TLAS,
    /// placement table, history or skinning state.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) fn prime_page(
        device: &SamplingDevice,
        mesh: &super::super::super::Mesh,
    ) -> Result<crate::NativeSubmission> {
        Self::prime_meshes(device, &[mesh])
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native::scene3d) fn prime_meshes(
        device: &SamplingDevice,
        meshes: &[&super::super::super::Mesh],
    ) -> Result<crate::NativeSubmission> {
        let chains: Vec<_> = meshes.iter().map(|mesh| LodChain::new(mesh)).collect();
        let mut cache = Self::new(device);
        let view = cache.prepare(
            chains
                .iter()
                .enumerate()
                .map(|(i, chain)| (i as u64, chain, Mat4::IDENTITY, 0)),
            Opacity::default(),
            1,
            |_| QueryFlags::default(),
        )?;
        let mut batch = crate::NativeShaderBatch::new(&device.context);
        view.bind(&mut batch)?;
        batch.submit()
    }

    // Keep CPU-authored placements editable without losing the previous pose.
    pub(in crate::native::scene3d) fn fixed_poses(&mut self) -> Result<&QueryView> {
        let v = self
            .view
            .as_mut()
            .filter(|v| v.motion.is_none() && v.map.built.get())
            .ok_or_else(|| invalid("submit a fixed ray scene before updating poses"))?;
        self.edits.clear();
        let by_mesh = v.batch_poses(self.policy);
        if !by_mesh {
            // PTLAS needs explicit instance writes for changed bounds.
            self.edits
                .extend(v.keys.iter().enumerate().filter_map(|(i, &key)| {
                    v.inputs[key.slot]
                        .pose
                        .as_ref()
                        .is_some_and(PoseInput::changed)
                        .then_some((i, key))
                }));
        }
        v.patch(&self.device, &self.edits, self.policy)?;
        v.stats.checked_instances = if by_mesh { 0 } else { v.keys.len() };
        Ok(v)
    }

    /// Select the native BLAS representation independently of LOD and TLAS policy.
    /// A successful change invalidates the existing query view and motion cursor.
    /// # Errors
    /// An unavailable RTX Mega Geometry request leaves the current view untouched.
    pub fn set_ray_geometry(&mut self, geometry: super::RayGeometry) -> Result<()> {
        if self.geometry == geometry {
            return Ok(());
        }
        if geometry == super::RayGeometry::RtxMegaGeometry
            && !self.device.supports_rtx_mega_geometry()
        {
            return Err(invalid(
                "RTX Mega Geometry unavailable on this device. Select Tileink geometry or enable NVIDIA cluster acceleration structures.",
            ));
        }
        self.view = None;
        self.cursor = None;
        self.geometry = geometry;
        Ok(())
    }
    fn prepare<'a>(
        &mut self,
        entries: impl Iterator<Item = Entry<'a>> + Clone,
        opacity: Opacity,
        material_count: usize,
        flags: impl Fn(u64) -> QueryFlags,
    ) -> Result<&QueryView> {
        self.policy.validate()?;
        self.cursor = None;
        if let Some(lod) = self.lod {
            lod.validate()?;
            let mut choices = Vec::new();
            let mut visited = rustc_hash::FxHashMap::default();
            for entry in entries {
                if entry.3 >= material_count {
                    return Err(invalid("missing query material"));
                }
                let policy = flags(entry.0);
                if policy.mask == 0 {
                    continue;
                }
                let Some((mesh, page)) = lod.select(entry.1, entry.2, &mut visited)? else {
                    continue;
                };
                choices.push((entry, mesh, page, policy));
            }
            let view = self.sync(
                choices
                    .iter()
                    .map(|(e, m, p, f)| (*e, p.as_deref().unwrap_or(*m), *f)),
                |_, f| f,
                opacity,
                material_count,
            )?;
            view.pages = choices.into_iter().filter_map(|(_, _, p, _)| p).collect();
            return Ok(view);
        }
        let view = self.sync(
            entries.map(|e| (e, e.1.original, QueryFlags::default())),
            |id, _| flags(id),
            opacity,
            material_count,
        )?;
        view.pages.clear();
        Ok(view)
    }
    fn sync<'a>(
        &mut self,
        entries: impl Iterator<Item = (Entry<'a>, &'a super::super::super::Mesh, QueryFlags)> + Clone,
        flags: impl Fn(u64, QueryFlags) -> QueryFlags,
        opacity: Opacity,
        material_count: usize,
    ) -> Result<&mut QueryView> {
        let d = &self.device;
        if !d.supports_ray_queries() {
            return Err(invalid("hardware ray queries unavailable"));
        }
        // Visit the scene once on unchanged frames. Evaluate the caller's
        // policy once even when we must rebuild the GPU instance table.
        self.policies.clear();
        self.edits.clear();
        // A rejected CPU edit must leave the last GPU snapshot usable.
        let old = self.view.as_mut().filter(|v| v.motion.is_none());
        let mut stable = old.as_deref().is_some_and(|v| v.opacity == opacity);
        // A shared pose can move thousands of placements without changing a
        // single transform. Keep CPU edits proportional to real row changes.
        let mesh_dirty_flags = old.as_deref().is_some_and(|v| v.batch_poses(self.policy));
        let mut active = 0;
        let mut paged = false;
        let mut batch = super::membership::Batch::default();
        for ((id, chain, model, material), mesh, policy) in entries.clone() {
            if material >= material_count {
                return Err(invalid("missing query material"));
            }
            let mut policy = flags(id, policy);
            if let Some(&mask) = opacity.transport_masks.get(material) {
                policy.mask = mask;
            }
            self.policies.push(policy);
            if policy.mask == 0 {
                continue;
            }
            paged |= chain.motion_anchor.is_some();
            if stable && let Some(v) = old.as_deref() {
                if let Some(index) = v.slot(active)
                    && let Some(key) = v.keys.get(index)
                    && key.id == id
                    && key.anchor == chain.motion_anchor
                    && key.alpha == opacity.index(material)
                    && key.policy.endpoints == policy.endpoints
                    && match (chain.stream, v.inputs[key.slot].pose.as_ref()) {
                        (None, None) => true,
                        (Some(s), Some(p)) => Rc::ptr_eq(&s.storage, &p.source),
                        _ => false,
                    }
                    && mesh.holds_exact(&v.meshes[key.slot])
                {
                    let moved = model != key.model;
                    if key.policy != policy
                        || key.material != material
                        || moved
                        || (!mesh_dirty_flags
                            && v.inputs[key.slot]
                                .pose
                                .as_ref()
                                .is_some_and(PoseInput::changed))
                    {
                        // The retained transform was validated at insertion.
                        if moved {
                            super::update::validate(model)?;
                            #[cfg(feature = "dx12")]
                            if let Some(moving) = &mut self.moving {
                                moving.insert(id);
                            }
                        }
                        self.edits.push((
                            index,
                            InstanceKey {
                                model,
                                policy,
                                material,
                                ..*key
                            },
                        ));
                    }
                } else if active >= v.keys.len()
                    && chain.motion_anchor.is_none()
                    && chain.stream.is_none()
                    && let Some(slot) = v
                        .meshes
                        .iter()
                        .enumerate()
                        .position(|(s, m)| v.inputs[s].pose.is_none() && mesh.holds_exact(m))
                {
                    batch.add.push(InstanceKey {
                        material,
                        id,
                        slot,
                        model,
                        policy,
                        limit: 0,
                        anchor: None,
                        alpha: opacity.index(material),
                        uv_pattern: mesh.uv_pattern,
                    });
                } else {
                    stable = false;
                }
            }
            active += 1;
        }
        if active == 0 {
            return Err(invalid("no queryable instances"));
        }
        if active > EXACT {
            return Err(invalid("query ID exceeds exact range"));
        }
        // Preserve an index only across structural edits, before the batch
        // path can move the old tail into holes. Never hash on pose updates.
        let previous = old
            .as_deref()
            .filter(|v| {
                self.stream_rigid
                    && (!stable || active != v.keys.len())
                    && v.map.built.get()
                    && v.opacity == opacity
                    && v.streamable()
            })
            .map(|v| {
                let by_id = v
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, key)| {
                        (
                            key.id,
                            (
                                i as u32,
                                key.policy,
                                key.material,
                                Rc::downgrade(&v.inputs[key.slot].geometry),
                            ),
                        )
                    })
                    .collect::<rustc_hash::FxHashMap<_, _>>();
                (Rc::downgrade(&v.identity), by_id)
            });
        let mut done = false;
        if let Some(v) = old
            && stable
            && v.allocation
                == (
                    self.policy.growth,
                    self.policy.min_capacity,
                    self.policy.tlas,
                )
        {
            if v.keys.len() == active && (v.map.built.get() || self.edits.is_empty()) {
                self.edits.sort_unstable_by_key(|e| e.0);
                if (!v.map.organized()
                    || self.edits.iter().all(|(i, next)| {
                        let current = v.keys[*i];
                        !v.map.owns_mesh(current.slot)
                            || (current.model == next.model && current.policy == next.policy)
                    }))
                    && v.map
                        .groups
                        .as_ref()
                        .is_none_or(|g| super::pose_groups::compatible(g, &v.keys, &self.edits))
                {
                    v.patch(d, &self.edits, self.policy)?;
                    done = true;
                }
            } else if active != v.keys.len()
                && v.transform_count() == v.keys.len()
                && v.map.groups.is_none()
                && !v.map.organized()
            {
                if active < v.keys.len() {
                    batch.remove.extend_from_slice(&v.order[active..]);
                }
                done = v.batch(d, self.policy, batch, &mut self.edits)?;
            }
        }
        if !done {
            #[cfg(feature = "dx12")]
            if let Some((view, moving)) = self
                .view
                .as_ref()
                .filter(|v| v.motion.is_none())
                .zip(self.moving.as_mut())
            {
                // A preceding topology change can end the fast slot scan.
                // Still keep independently moving placements out of any
                // replacement compound BLAS.
                let before: rustc_hash::FxHashMap<_, _> =
                    view.keys.iter().map(|k| (k.id, k.model)).collect();
                for ((id, _, model, _), _, _) in entries.clone() {
                    if before.get(&id).is_some_and(|old| *old != model) {
                        moving.insert(id);
                    }
                }
            }
            let selected = entries.enumerate().filter_map(|(i, (e, m, _))| {
                let f = self.policies[i];
                (f.mask != 0).then_some((e, m, f))
            });
            self.view = Some(super::compile::compile(
                self, selected, active, paged, opacity,
            )?);
            #[cfg(feature = "dx12")]
            if let Some((view, moving)) = self.view.as_ref().zip(self.moving.as_mut()) {
                moving.retain(|id| view.ids.contains(id));
            }
        }
        let v = self
            .view
            .as_mut()
            .ok_or_else(|| invalid("missing query view"))?;
        if let Some((previous, by_id)) = previous
            && v.geometry_parent.is_none()
            && v.streamable()
        {
            let rows: Box<[u32]> = v
                .keys
                .iter()
                .map(|k| {
                    by_id
                        .get(&k.id)
                        .filter(|(_, flags, material, source)| {
                            *flags == k.policy
                                && *material == k.material
                                && source.ptr_eq(&Rc::downgrade(&v.inputs[k.slot].geometry))
                        })
                        .map_or(u32::MAX, |r| r.0)
                })
                .collect();
            if rows.iter().any(|&i| i != u32::MAX) {
                v.geometry_parent = Some(previous);
                v.streamed_rows = Some(rows);
            }
        }
        v.stream_slots = self.stream_slots;
        v.material_count = material_count;
        v.stats.checked_instances = self.policies.len();
        Ok(v)
    }
}
