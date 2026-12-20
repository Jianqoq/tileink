//! Page-granular residency for rigid geometry. A posed mesh retains one
//! ordered index stream so all its instances reference one pose snapshot.
//! Only idle entries are evictable. GPU submissions hold their own leases.
use super::{Cut, FxHashMap, Mesh, Motion, Rc, Result, Source, Tracking, Weak, invalid};
use crate::native::scene3d::{
    LodChain, Renderer3D, SceneFrame, SceneStats, View,
    pbr::{Instance, Material, RayGeometry, Scene},
};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    owner: *const Source,
    posed: bool,
    cut: Cut,
}
struct Entry {
    owner: Weak<Source>,
    mesh: Rc<Mesh>,
    used: u64,
    bytes: u64,
}
impl Entry {
    fn acceleration_bytes(&self) -> u64 {
        self.mesh.lod.as_ref().map_or(0, |p| p.bytes())
    }
    fn cost(&self) -> u64 {
        self.bytes + self.acceleration_bytes()
    }
}
pub(in crate::native::scene3d) struct Pool {
    cuts: FxHashMap<Key, Entry>,
    clock: u64,
    budget: u64,
    clustered: bool,
    page_ids: FxHashMap<(u64, usize), u64>,
    next_id: u64,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            cuts: FxHashMap::default(),
            clock: 0,
            budget: 64 << 20,
            clustered: false,
            page_ids: FxHashMap::default(),
            next_id: u64::MAX,
        }
    }
}

impl Renderer3D {
    /// Maximum bytes of inactive continuous LOD buffers and their static ray
    /// acceleration structures. Zero evicts every unused cut. Current frames and active geometry
    /// are independent of this limit, so pressure cannot relax the error goal.
    pub fn set_lod_cache_budget(&mut self, bytes: u64) {
        if self.shared_geometry.budget != bytes {
            self.shared_geometry.budget = bytes;
            self.shared_geometry.trim(&self.context.mega_geometry);
        }
    }
}

impl Pool {
    fn clear(&mut self) {
        self.cuts.clear();
        self.page_ids.clear();
    }
    fn trim(&mut self, state: &crate::native::scene3d::mega::State) {
        let mut idle = 0;
        self.cuts.retain(|_, entry| {
            if entry.owner.strong_count() == 0 {
                return false;
            }
            if entry.used != self.clock {
                idle += entry.cost();
            }
            true
        });
        if idle == 0 || (idle <= self.budget && !state.geometry.over() && !state.clas.over()) {
            return;
        }
        // A CLAS-only eviction leaves the raster page intact. Do not infer
        // space reclaimed from page sizes: submissions and posed cuts may
        // still share an allocation. The live reservations decide when to stop.
        let mut order: Vec<_> = self
            .cuts
            .iter()
            .filter(|(_, e)| e.used != self.clock)
            .map(|(key, e)| (e.used, key.clone()))
            .collect();
        order.sort_unstable_by_key(|e| e.0);
        for (_, key) in order {
            if idle > self.budget || state.geometry.over() {
                if let Some(entry) = self.cuts.remove(&key) {
                    idle -= entry.cost();
                }
            } else if state.clas.over() {
                if let Some(lod) = &self.cuts[&key].mesh.lod {
                    lod.release_clustered();
                }
            } else {
                break;
            }
        }
    }
    fn acquire(
        &mut self,
        source: &Rc<Source>,
        mesh: &Mesh,
        posed: bool,
        cut: Cut,
        stats: &mut SceneStats,
    ) -> Result<Rc<Mesh>> {
        let key = Key {
            owner: Rc::as_ptr(source),
            posed,
            cut,
        };
        let bind = if let Some(entry) = self.cuts.get_mut(&key) {
            if entry.mesh.ray_partition.is_some() == self.clustered {
                if entry.used != self.clock {
                    entry.used = self.clock;
                    stats.virtual_pages += key.cut.pages();
                }
                return Ok(Rc::clone(&entry.mesh));
            }
            // A representation switch only changes the index suffix.
            // Keep the compact vertex allocation for this exact cut.
            Some(entry.mesh.exact()?)
        } else if posed {
            source.binding()
        } else {
            None
        };
        let mut selected = source.load(
            &mesh.context,
            &key.cut,
            posed,
            self.clustered,
            bind.as_deref(),
        )?;
        selected.lod = if posed {
            mesh.lod.clone()
        } else {
            mesh.lod.as_ref().map(|s| s.rigid_page())
        };
        let selected = Rc::new(selected);
        let geometry = selected.exact()?;
        let bytes = geometry.profile_bytes(&mut BTreeSet::new());
        stats.virtual_pages += key.cut.pages();
        stats.page_upload_bytes += if let Some(bind) = bind {
            let mut seen = BTreeSet::new();
            bind.profile_bytes(&mut seen);
            geometry.profile_bytes(&mut seen)
        } else {
            bytes
        };
        self.cuts.insert(
            key,
            Entry {
                owner: Rc::downgrade(source),
                mesh: Rc::clone(&selected),
                used: self.clock,
                bytes,
            },
        );
        Ok(selected)
    }
}

impl Cut {
    fn pages(&self) -> usize {
        self.0.chunk_by(|a, b| a.page == b.page).count()
    }
}

fn protected(m: &Material) -> bool {
    m.blend
        || m.cutoff.is_some()
        || m.transmission > 0.
        || m.diffuse_transmission > 0.
        || (m.emissive_strength > 0. && m.emissive != [0.; 3])
        || m.shader.is_some()
        || m.metallic > 0.
        || m.clearcoat > 0.
}

pub(in crate::native::scene3d) fn render(
    scene: &Scene<'_>,
    renderer: &mut Renderer3D,
    view: View,
    size: [u32; 2],
    geometry: Option<RayGeometry>,
    draw: impl FnOnce(&Scene<'_>, &mut Renderer3D) -> Result<SceneFrame>,
) -> Result<SceneFrame> {
    let pool = &mut renderer.shared_geometry;
    if size.contains(&0) || scene.max_error_pixels == 0. {
        // Explicitly disabling LOD must release all optional cut leases.
        pool.clear();
        return draw(scene, renderer);
    }
    if !scene.max_error_pixels.is_finite() || scene.max_error_pixels < 0. {
        return Err(invalid("invalid shared geometry error"));
    }
    if !scene
        .instances
        .iter()
        .any(|i| i.geometry.original.lod_source().is_some())
    {
        pool.clear();
        return draw(scene, renderer);
    }
    if let Some(mode) = geometry {
        pool.clustered = mode == RayGeometry::RtxMegaGeometry;
    }
    let vp = view.matrices(size)?;
    pool.clock = pool.clock.wrapping_add(1);
    let mut stats = SceneStats::default();
    // Instances sharing a deforming stream must share one posed topology as
    // well. Take the union of their refinements *before* allocating any cut.
    // This preserves instancing, including a full-detail requirement from
    // just one shadow caster. Rigid instances can select independently.
    struct Request<'a> {
        mesh: &'a Mesh,
        source: &'a Rc<Source>,
        posed: bool,
        open: Option<Vec<bool>>,
    }
    let mut poses = FxHashMap::default();
    let mut requests = Vec::new();
    let mut slots = Vec::with_capacity(scene.instances.len());
    for instance in scene.instances {
        let chain = instance.geometry;
        let mesh = chain.original;
        let Some(source) = mesh.lod_source() else {
            slots.push(None);
            continue;
        };
        let material = scene
            .materials
            .get(instance.material)
            .ok_or_else(|| invalid("missing LOD material"))?;
        let slot = if let Some(pose) = chain.stream {
            *poses
                .entry((Rc::as_ptr(source), Rc::as_ptr(&pose.image.state)))
                .or_insert(requests.len())
        } else {
            requests.len()
        };
        slots.push(Some(slot));
        if slot == requests.len() {
            requests.push(Request {
                mesh,
                source,
                posed: chain.stream.is_some(),
                open: Some(vec![false; source.nodes.len()]),
            });
        }
        let demand = &mut requests[slot].open;
        let Some(open) = demand else { continue };
        let motion = chain.stream.map_or_else(
            || Some(Motion::default()),
            |pose| Tracking::motion(pose, source),
        );
        if protected(material)
            || !motion.is_some_and(|motion| {
                source.refine(
                    vp * instance.model,
                    size,
                    scene.max_error_pixels,
                    motion,
                    open,
                )
            })
        {
            *demand = None;
        }
    }
    let mut selected = Vec::with_capacity(requests.len());
    for r in requests {
        let mut pieces = Vec::new();
        if let Some(open) = r.open {
            let cut = r.source.cut(&open);
            if r.posed {
                pieces.push((0, pool.acquire(r.source, r.mesh, true, cut, &mut stats)?));
            } else {
                for group in cut.0.chunk_by(|a, b| a.page == b.page) {
                    let page = Cut(group.to_vec());
                    let mesh = pool.acquire(r.source, r.mesh, false, page, &mut stats)?;
                    pieces.push((group[0].page, mesh));
                }
            }
        }
        selected.push(pieces);
    }
    pool.trim(&renderer.context.mega_geometry);
    // A posed level change can reuse a bind allocation. Count that
    // allocation once even when the previous cut remains warm.
    let mut seen = BTreeSet::new();
    for (key, entry) in &pool.cuts {
        stats.resident_bytes += if key.posed {
            entry.mesh.exact()?.profile_bytes(&mut seen)
        } else {
            entry.bytes
        };
    }
    let mut result = if selected.iter().all(Vec::is_empty) {
        pool.page_ids.clear();
        draw(scene, renderer)?
    } else {
        // Place the first page in the original instance slot. Additional
        // pages have private draw IDs but use their owner's transform and
        // public hit ID. No application ID range is reserved.
        let mut chains = Vec::with_capacity(slots.len());
        let mut extras = Vec::new();
        for (i, (slot, instance)) in slots.into_iter().zip(scene.instances).enumerate() {
            let chain =
                if let Some(((_, mesh), rest)) = slot.and_then(|s| selected[s].split_first()) {
                    stats.simplified += 1;
                    let mut chain = LodChain::new(mesh);
                    if let Some(pose) = instance.geometry.stream {
                        chain = chain.with_stream(pose, instance.geometry.previous)?;
                    }
                    for (page, mesh) in rest {
                        let mut extra = LodChain::new(mesh);
                        extra.motion_anchor =
                            Some(u32::try_from(i).map_err(|_| invalid("too many LOD instances"))?);
                        extras.push((i, *page, extra));
                    }
                    Some(chain)
                } else {
                    None
                };
            chains.push(chain);
        }
        let mut instances: Vec<_> = scene
            .instances
            .iter()
            .zip(&chains)
            .map(|(i, choice)| Instance {
                geometry: choice.as_ref().unwrap_or(i.geometry),
                motion_id: i.motion_id,
                model: i.model,
                material: i.material,
            })
            .collect();
        if extras.is_empty() {
            pool.page_ids.clear();
        } else {
            let user_ids: rustc_hash::FxHashSet<_> =
                scene.instances.iter().map(|i| i.motion_id).collect();
            let mut current = FxHashMap::default();
            for (i, page, geometry) in &extras {
                let object = &scene.instances[*i];
                let key = (object.motion_id, *page);
                let motion_id = pool
                    .page_ids
                    .get(&key)
                    .copied()
                    .filter(|id| !user_ids.contains(id))
                    .unwrap_or_else(|| {
                        while user_ids.contains(&pool.next_id) {
                            pool.next_id = pool.next_id.wrapping_sub(1);
                        }
                        let id = pool.next_id;
                        pool.next_id = pool.next_id.wrapping_sub(1);
                        id
                    });
                current.insert(key, motion_id);
                instances.push(Instance {
                    geometry,
                    motion_id,
                    material: object.material,
                    model: object.model,
                });
            }
            pool.page_ids = current;
        }
        let resolved = Scene {
            atlas: scene.atlas,
            materials: scene.materials,
            instances: &instances,
            msaa: scene.msaa,
            max_error_pixels: scene.max_error_pixels,
            max_transparent_layers: scene.max_transparent_layers,
        };
        draw(&resolved, renderer)?
    };
    // The draw publishes the actual BLAS/CLAS lease, including on a page
    // first brought in by a raster-only pass.
    if renderer.context.mega_geometry.clas.over() {
        renderer
            .shared_geometry
            .trim(&renderer.context.mega_geometry);
    }
    result.stats.lod_acceleration_bytes = renderer
        .shared_geometry
        .cuts
        .values()
        .map(Entry::acceleration_bytes)
        .sum();
    result.stats.virtual_pages += stats.virtual_pages;
    result.stats.page_upload_bytes += stats.page_upload_bytes;
    result.stats.resident_bytes += stats.resident_bytes;
    result.stats.simplified += stats.simplified;
    Ok(result)
}
