//! Page-granular residency for rigid geometry. A posed mesh retains one
//! ordered index stream so all its instances reference one pose snapshot.
//! Only idle entries are evictable. GPU submissions hold their own leases.
use super::{Cut, FxHashMap, Mesh, Motion, Rc, Result, Source, Tracking, Weak, invalid};
use crate::native::scene3d::{
    LodChain, Renderer3D, SceneFrame, SceneStats, View,
    pbr::{Instance, Material, RayGeometry, Scene},
};
use std::collections::BTreeSet;
mod packed;
use packed::Packing;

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
    // Separate vertex and index allocations for each burst of compact pages.
    // Weak pool references can only append before the first GPU submission.
    streams: [super::graphics::GeometryPool; 2],
    clock: u64,
    budget: u64,
    clustered: bool,
    page_ids: FxHashMap<(u64, usize), u64>,
    next_id: u64,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            streams: Default::default(),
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
            &self.streams,
        )?;
        let pages = key.cut.pages();
        selected.lod = if posed {
            mesh.lod.clone()
        } else {
            mesh.lod.as_ref().map(|s| s.rigid_cut(pages))
        };
        let selected = Rc::new(selected);
        let geometry = selected.exact()?;
        // Scene stats count payload, not allocator slack. The geometry budget
        // separately charges a shared backing allocation exactly once.
        let indices = u64::from(geometry.index.len);
        let bytes = u64::from(geometry.vertex.len) + indices;
        stats.virtual_pages += pages;
        stats.page_upload_bytes += if bind.is_some() { indices } else { bytes };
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

// Each rigid page normally takes a separate TLAS instance. Decide before
// allocating per-instance cuts or draw IDs. When the upper bound fits, even
// very uneven workloads keep independent per-instance selection.
fn page_limit(pages: impl ExactSizeIterator<Item = usize>, capacity: usize) -> usize {
    let per_instance = capacity / pages.len().max(1);
    let mut remaining = capacity;
    for n in pages {
        let Some(left) = remaining.checked_sub(n.max(1)) else {
            return per_instance.max(1);
        };
        remaining = left;
    }
    usize::MAX
}

// Instances sharing a deforming stream must share one posed topology as
// well. Take the union of their refinements *before* allocating any cut.
// This preserves instancing, including a full-detail requirement from
// just one shadow caster. Rigid instances can select independently.
struct Request<'a> {
    mesh: &'a Mesh,
    source: &'a Rc<Source>,
    posed: bool,
    packed: bool,
    open: Option<Vec<bool>>,
}

struct Plan<'a> {
    requests: Vec<Request<'a>>,
    slots: Vec<Option<usize>>,
}

impl<'a> Plan<'a> {
    fn for_capacity(
        scene: &Scene<'a>,
        vp: glam::Mat4,
        size: [u32; 2],
        capacity: usize,
    ) -> Result<Self> {
        let mut packing = Packing::inspect(scene, vp, size, capacity);
        if !packing.certain {
            let independent = Self::select(scene, vp, size, None)?;
            if independent.limit(capacity) == usize::MAX {
                return Ok(independent);
            }
        }
        // A few heavily instanced sources may account for almost all
        // requested page IDs. Try the remaining independent pages after
        // those placements share their cuts. Packing every large unique
        // mesh up front would invalidate its entire BLAS on one page edit.
        let mut plan = Self::select(scene, vp, size, Some(&mut packing))?;
        let limit = plan.limit(capacity);
        if limit != usize::MAX {
            for request in &mut plan.requests {
                request.packed |= request.source.nodes.len() > limit;
            }
        }
        Ok(plan)
    }

    fn select(
        scene: &Scene<'a>,
        vp: glam::Mat4,
        size: [u32; 2],
        mut packing: Option<&mut Packing>,
    ) -> Result<Self> {
        let limit = packing.as_ref().map_or(usize::MAX, |p| p.limit);
        let mut shared = FxHashMap::default();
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
            if chain.stream.is_none() {
                if protected(material) {
                    slots.push(None);
                    continue;
                }
                if source.nodes.len() > limit
                    && let Some(group) = packing.as_mut().and_then(|p| p.group(source))
                {
                    slots.push(group.select(
                        source,
                        mesh,
                        vp * instance.model,
                        size,
                        scene.max_error_pixels,
                        &mut requests,
                    ));
                    continue;
                }
            }
            // Posed cuts require a single ordered index stream. A rigid
            // placement can keep independent pages while IDs are available.
            let packed = chain.stream.is_some();
            let slot = if chain.stream.is_some() {
                let pose = chain.stream.map(|pose| Rc::as_ptr(&pose.storage));
                *shared
                    .entry((Rc::as_ptr(source), pose))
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
                    packed,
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

        Ok(Self { requests, slots })
    }

    // Count one slot for every source placement, even an exact or posed
    // mesh. DAG nodes bound the page count but many aren't in the cut.
    // Only a confirmed overflow of the selected pages warrants sharing.
    fn limit(&self, capacity: usize) -> usize {
        let selected = self.slots.iter().map(|slot| {
            let request = &self.requests[(*slot)?];
            (!request.packed).then_some((request.source, request.open.as_deref()?))
        });
        let bound = page_limit(
            selected
                .clone()
                .map(|entry| entry.map_or(1, |(src, _)| src.nodes.len())),
            capacity,
        );
        if bound == usize::MAX {
            return bound;
        }
        page_limit(
            selected.map(|entry| entry.map_or(1, |(src, open)| src.cut_page_count(open))),
            capacity,
        )
    }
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
    // The raster and ray passes must choose the same geometry. Keep the
    // expanded TLAS in range before acquiring GPU pages or assigning IDs.
    let capacity = crate::native::scene3d::sampling::scene::EXACT;
    let Plan { requests, slots } = Plan::for_capacity(scene, vp, size, capacity)?;
    let mut selected = Vec::with_capacity(requests.len());
    for r in requests {
        let mut pieces = Vec::new();
        if let Some(open) = r.open {
            let cut = r.source.cut(&open);
            if r.packed {
                pieces.push((0, pool.acquire(r.source, r.mesh, r.posed, cut, &mut stats)?));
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

#[test]
fn page_limit_reserves_exact_ids_and_bounds_rigid_expansion() {
    let slots = [1, 0, 10, 1, 10];
    assert_eq!(page_limit(slots.into_iter(), 23), usize::MAX);
    let budget = page_limit(slots.into_iter(), 22);
    assert_eq!(budget, 4);
    let slot_count = |pages: usize| if pages > budget { 1 } else { pages.max(1) };
    assert!(slots.into_iter().map(slot_count).sum::<usize>() <= 22);
    // A single very large source need not share its cut when space is free.
    assert_eq!(page_limit([19, 1].into_iter(), 20), usize::MAX);
    assert_eq!(page_limit([usize::MAX, 3].into_iter(), 8), 4);
}

#[test]
fn instance_pressure_keeps_exact_occluders_without_promoting_distant_copies() -> Result<()> {
    use crate::native::scene3d::{Msaa, pbr::Atlas};
    use glam::{Mat4, Vec3};

    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (mut vertices, indices) = super::super::tests::grid(192);
    for vertex in &mut vertices {
        let [x, y, _] = vertex.position;
        vertex.position[2] = 0.1 * (x * 16.).sin() * (y * 16.).cos();
    }
    let mesh = Mesh::with_continuous_lod(&ctx, &vertices, &indices, None)?;
    let chain = LodChain::new(&mesh);
    let (atlas, upload) = Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let make = |motion_id, x, scale, material| Instance {
        geometry: &chain,
        motion_id,
        model: Mat4::from_translation(Vec3::new(x, 0., 0.5)) * Mat4::from_scale(Vec3::splat(scale)),
        material,
    };
    let mut copies = [
        make(1, 4., 0.5, 0), // outside the frustum
        make(2, 0., 0.01, 0),
        make(3, 0.3, 0.01, 0),
        make(6, -0.3, 0.012, 0),
        make(4, 0., 0.01, 1),  // transparent surface
        make(5, 0.8, 0.35, 0), // partially visible
    ];
    let materials = [0., 0.9].map(|transmission| Material {
        metallic: 0.,
        double_sided: true,
        transmission,
        ..Default::default()
    });
    for reverse in [false, true] {
        if reverse {
            copies.reverse();
        }
        let scene = Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &copies,
            msaa: Msaa::Off,
            max_error_pixels: 1.,
            max_transparent_layers: 1,
        };
        let relaxed = Plan::for_capacity(&scene, Mat4::IDENTITY, [512; 2], usize::MAX)?;
        assert!(relaxed.requests.iter().all(|r| !r.packed));
        assert_ne!(relaxed.limit(copies.len()), usize::MAX);
        let packed = Plan::for_capacity(&scene, Mat4::IDENTITY, [512; 2], copies.len())?;
        assert_eq!(packed.limit(copies.len()), usize::MAX);
        let mut distant = None;
        for (i, copy) in copies.iter().enumerate() {
            if !matches!(copy.motion_id, 2 | 3 | 6) {
                assert!(packed.slots[i].is_none());
                continue;
            }
            let slot = packed.slots[i].expect("distant copy was promoted to the original");
            if copy.motion_id != 6 {
                assert_eq!(slot, *distant.get_or_insert(slot));
            }
            let request = &packed.requests[slot];
            assert!(request.packed);
            let open = request.open.as_ref().unwrap();
            let required = relaxed.requests[relaxed.slots[i].unwrap()]
                .open
                .as_ref()
                .unwrap();
            assert!(required.iter().zip(open).all(|(a, b)| !a || *b));
            let n: usize = request
                .source
                .cut(open)
                .0
                .iter()
                .map(|c| c.count as usize)
                .sum();
            assert!(n > 0 && n * 2 <= indices.len());
        }
    }

    // A high replication count can exhaust the ID domain. Once those
    // placements share a cut, a different, singly placed mesh may still
    // stream its pages independently. Recover only the slots that fit.
    let unique = Mesh::with_continuous_lod(&ctx, &vertices, &indices, None)?;
    let unique_chain = LodChain::new(&unique);
    let mut mixture: Vec<_> = (0..8).map(|id| make(id, 0., 0.125, 0)).collect();
    mixture[0].geometry = &unique_chain;
    let scene = Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &mixture,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let all = Plan::for_capacity(&scene, Mat4::IDENTITY, [512; 2], usize::MAX)?;
    let request = &all.requests[all.slots[0].unwrap()];
    let pages = request
        .source
        .cut_page_count(request.open.as_deref().unwrap());
    assert!(pages > 1);
    let capacity = mixture.len() + pages - 1;
    assert_ne!(all.limit(capacity), usize::MAX);
    for available in [capacity - 1, capacity] {
        let plan = Plan::for_capacity(&scene, Mat4::IDENTITY, [512; 2], available)?;
        assert_eq!(plan.limit(available), usize::MAX);
        let unique = &plan.requests[plan.slots[0].unwrap()];
        assert_eq!(unique.open, request.open);
        assert_eq!(unique.packed, available < capacity);
        assert!(plan.slots[1..].iter().all(|s| *s == plan.slots[1]));
        assert!(plan.slots[1].is_none_or(|slot| plan.requests[slot].packed));
    }
    Ok(())
}

#[test]
fn packed_rigid_cut_keeps_its_hits_in_a_mixed_tlas() -> Result<()> {
    use crate::native::scene3d::{
        Msaa,
        pbr::Atlas,
        sampling::{
            SamplingDevice,
            scene::{GpuQueries, QueryCache, QueryFlags},
        },
    };
    use glam::{Mat4, Vec3};

    let ctx = crate::scene3d::lifetime_tests::context()?;
    let device = SamplingDevice::new(&ctx);
    if !device.supports_rtx_mega_geometry() {
        assert!(std::env::var_os("TILEINK_REQUIRE_RTX_MEGA_GEOMETRY").is_none());
        return Ok(());
    }

    let (vertices, indices) = super::super::tests::grid(80);
    let mesh = Mesh::with_continuous_lod(&ctx, &vertices, &indices, None)?;
    let source = mesh.lod_source().unwrap();
    let cut = source.cut(&vec![true; source.nodes.len()]);
    assert!(cut.pages() > 1);
    let page = Cut(cut
        .0
        .chunk_by(|a, b| a.page == b.page)
        .next()
        .unwrap()
        .to_vec());
    let mut pool = Pool {
        clustered: true,
        ..Pool::default()
    };
    let mut stats = SceneStats::default();
    let packed = pool.acquire(source, &mesh, false, cut, &mut stats)?;
    let single = pool.acquire(source, &mesh, false, page, &mut stats)?;
    let (v, i) = super::super::tests::grid(1);
    let fixed = Mesh::with_spatial_ray_clusters(&ctx, &v, &i, None)?;
    let chains = [&*packed, &*single, &fixed].map(LodChain::new);
    let copies = std::array::from_fn::<_, 3, _>(|i| Instance {
        geometry: &chains[i],
        motion_id: i as u64 + 1,
        material: 0,
        model: Mat4::from_translation(-Vec3::Z * (i + 1) as f32),
    });
    let (atlas, upload) = Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let materials = [Material {
        double_sided: true,
        ..Material::default()
    }];
    let mut cache = QueryCache::new(&device);
    cache.set_ray_geometry(RayGeometry::RtxMegaGeometry)?;
    let mut query = GpuQueries::new(&device, [1, 1])?;
    let rays = device.upload([1, 2], &[[0.107, 0.213, 0., 0.], [0., 0., -1., 5.]])?;
    let mut reference = None;
    let mut remaining = 0;
    // The single page and fixed mesh keep their clusters. A packed cut
    // must still support native CLAS when no other geometry remains.
    for instances in [&copies[1..], &copies[..1], &copies[..], &copies[..1]] {
        let scene = Scene {
            atlas: &atlas,
            materials: &materials,
            instances,
            msaa: Msaa::Off,
            max_error_pixels: 1.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        assert_eq!(view.ray_geometry(), RayGeometry::RtxMegaGeometry);
        let count = view.ray_clusters();
        query.run(view, &rays, 255)?.wait()?;
        if instances[0].motion_id != 1 {
            remaining = count;
            assert!(remaining > 1);
            continue;
        }
        let hit = device.read_f32(query.texture())?[0];
        assert_eq!((hit[0], hit[2], hit[3]), (1., 1., 1.));
        assert_eq!(*reference.get_or_insert(hit), hit);
        if instances.len() == 1 {
            assert!(count > 1);
        } else {
            assert_eq!(count, remaining);
        }
    }
    ctx.check_validation()?;
    Ok(())
}
