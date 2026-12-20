//! CPU residency follows asynchronous positive GPU requests. No CPU camera
//! or projected-error traversal. Coarse ancestors win ties under pressure.
use super::{
    Attributes, Cell, ComputeBatch, Demand, NativeTexture, Node, Rc, Recording, RefCell,
    ResourceId, Result, SceneStats, Vertex, WIDTH, codec, invalid,
};
use crate::native::runtime::compute::TextureCopy;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

const MISSING: u32 = u32::MAX;
type Texel = [f32; 4];
mod ray_cut;
struct Block {
    depth: usize,
    data: super::Payload,
    len: usize,
    pinned: bool,
    clusters: [u32; 2],
}
fn block(id: usize, level: usize, node: &Node, v: &[Vertex], a: &[Attributes]) -> Result<Block> {
    // Relative triangle links stay valid at every slot address. Attribute
    // values are numeric floats, including UV sets and tangent handedness.
    let n = node.indices.len() / 3;
    let mut out = vec![[0.; 4]; n];
    let mut map = FxHashMap::default();
    for (k, tri) in node.indices.as_chunks::<3>().0.iter().enumerate() {
        for (j, &index) in tri.iter().enumerate() {
            let offset = *map.entry(index).or_insert_with(|| {
                let first = out.len();
                let Vertex {
                    position: [x, y, z],
                    normal: [nx, ny, nz],
                    uv: [s, t],
                } = v[index as usize];
                let Attributes {
                    tangent,
                    color,
                    extra_uv: [[u, v], [b, c], [d, e]],
                } = a[index as usize];
                out.extend([
                    [x, y, z, 0.],
                    [nx, ny, nz, 0.],
                    [s, t, u, v],
                    tangent,
                    color,
                    [b, c, d, e],
                ]);
                first
            });
            out[k][j] = (offset - k) as f32;
        }
    }
    // The fourth triangle lane was padding. Use an exactly representable
    // numeric tag, independent of the physical slot chosen after eviction.
    // Bits 0..15 identify a color, 16..22 give the cut level, 23 pins roots.
    for (k, c) in node.clusters.iter().enumerate() {
        let color = (id.wrapping_mul(257) + k) & 65535;
        let meta = color | (level.min(127) << 16) | (usize::from(node.parents == 0) << 23);
        let first = c.first as usize / 3;
        for entry in &mut out[first..first + c.count as usize / 3] {
            entry[3] = meta as f32;
        }
    }
    Ok(Block {
        depth: level,
        data: codec::pack(&out, n)?,
        len: out.len(),
        pinned: node.parents == 0,
        clusters: [0, node.clusters.len() as u32],
    })
}
impl Block {
    fn decode(&self) -> Recording<Vec<Texel>> {
        Ok(codec::unpack(&self.data.bytes()?, self.len)?)
    }
}
#[derive(Default)]
struct Residency {
    accepted: Option<Rc<Cell<bool>>>,
    pending: Option<super::disk::Pending>,
    occupied: Vec<Option<usize>>,
    addresses: Vec<u32>,
}
pub(super) struct Pages {
    disk_backed: bool,
    cuts: std::cell::OnceCell<Vec<ray_cut::Cut>>,
    blocks: Vec<Block>,
    slots: Cell<usize>,
    max_slots: usize,
    compressed: u64,
    roots: usize,
    stride: u32,
    current: RefCell<Residency>,
    pub levels: Vec<[u32; 2]>,
    pub graph: Vec<u32>,
    pub clusters: Vec<[u32; 4]>,
    pub demands: Rc<[Demand]>,
}
impl Pages {
    pub(super) fn spill(&mut self, writer: &mut super::disk::Writer) -> std::io::Result<()> {
        self.disk_backed = true;
        for block in &mut self.blocks {
            if !block.pinned {
                writer.spill(&mut block.data)?;
            }
        }
        Ok(())
    }

    pub fn pack(nodes: &[Node], v: &[Vertex], a: &[Attributes], budget: usize) -> Result<Self> {
        let mut parents = vec![Vec::new(); nodes.len()];
        let mut levels = Vec::<[u32; 2]>::new();
        let mut depth = Vec::<usize>::new();
        let mut clusters = Vec::new();
        for (id, node) in nodes.iter().enumerate() {
            let mut level = 0;
            for span in node.spans() {
                if let Some(child) = span[0].finer {
                    parents[child].push(id as u32);
                    level = level.max(depth[child] + 1);
                }
            }
            depth.push(level);
            if levels.len() == level {
                levels.push([id as u32, 0]);
            }
            levels[level][1] += 1;
            for c in &node.clusters {
                clusters.push([
                    id as u32,
                    c.finer.map_or(MISSING, |j| j as u32),
                    c.first / 3,
                    c.count / 3,
                ]);
            }
        }
        let mut graph = vec![0_u32; nodes.len() * 12];
        for (id, node) in nodes.iter().enumerate() {
            let [lo, hi] = node.bounds.extents();
            let start = graph.len() as u32;
            graph.extend_from_slice(&parents[id]);
            let row = &mut graph[id * 12..][..12];
            row[..3].copy_from_slice(&lo.map(f32::to_bits));
            row[3] = node.error.to_bits();
            row[4..7].copy_from_slice(&hi.map(f32::to_bits));
            row[7] = start;
            row[8] = parents[id].len() as u32;
        }
        let mut blocks = nodes
            .par_iter()
            .enumerate()
            .map(|(id, n)| block(id, depth[id], n, v, a).map_err(|e| e.to_string()))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| invalid(&e))?;
        let mut first = 0;
        for block in &mut blocks {
            block.clusters[0] = first;
            first += block.clusters[1];
        }
        let rows = blocks
            .iter()
            .map(|b| b.len.div_ceil(WIDTH as usize))
            .max()
            .unwrap_or(0);
        if !(1..=16384).contains(&rows) {
            return Err(invalid("invalid geometry page height"));
        }
        let roots = blocks.iter().filter(|b| b.pinned).count();
        let stride = rows as u32 * WIDTH;
        let slots = (roots + budget / (stride as usize * 16))
            .min(nodes.len())
            .min(16384 / rows);
        if slots < roots {
            return Err(invalid("geometry roots exceed atlas capacity"));
        }
        Ok(Self {
            disk_backed: false,
            cuts: std::cell::OnceCell::new(),
            compressed: blocks.iter().map(|b| b.data.len() as u64).sum(),
            blocks,
            slots: Cell::new(slots),
            max_slots: slots,
            roots,
            stride,
            current: RefCell::default(),
            levels,
            graph,
            clusters,
            demands: std::iter::repeat_with(Demand::default)
                .take(nodes.len())
                .collect(),
        })
    }
    pub const fn max_texels(&self) -> u32 {
        // Reserve a stable virtual range. The physical atlas may shrink.
        self.stride * self.max_slots as u32
    }
    pub const fn texels(&self) -> u32 {
        self.stride * self.slots.get() as u32
    }
    pub(super) const fn page_bytes(&self) -> usize {
        self.stride as usize * 16
    }
    pub(super) const fn capacity(&self) -> usize {
        self.max_slots - self.roots
    }
    pub(super) const fn child_slots(&self) -> usize {
        self.slots.get() - self.roots
    }
    pub(super) fn reset(&self, children: usize) {
        debug_assert!(children <= self.capacity());
        self.slots.set(children + self.roots);
        *self.current.borrow_mut() = Residency::default();
    }

    // With only pinned slots, or after the entire source fits, no possible
    // camera can change residency. Keep requesting every frame otherwise.
    pub(super) fn needs_feedback(&self) -> bool {
        let state = self.current.borrow();
        self.child_slots() > 0
            && (state.occupied.len() < self.blocks.len()
                || state.occupied.iter().any(Option::is_none))
    }

    fn select(&self, state: &mut Residency) -> Vec<(usize, usize)> {
        let slots = self.slots.get();
        // Once every page is resident there are no requests to prioritize.
        if state.occupied.len() == self.blocks.len() && state.occupied.iter().all(Option::is_some) {
            return Vec::new();
        }
        let mut wanted: Vec<_> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(i, b)| b.pinned || self.demands[*i].visible.get() != 0)
            .map(|(i, b)| (b.pinned, self.demands[i].visible.get(), i))
            .collect();
        // Partition around the most recent GPU requests in linear time.
        // Only sort newly uploaded pages when the per-frame limit can bind.
        if wanted.len() > slots {
            wanted.select_nth_unstable_by(slots, |a, b| b.cmp(a));
            wanted.truncate(slots);
        }
        let mut keep = vec![false; self.blocks.len()];
        for &(_, _, id) in &wanted {
            keep[id] = true;
        }
        state.addresses.resize(self.blocks.len(), MISSING);
        state.occupied.resize(slots, None);
        let mut free = Vec::new();
        for (slot, cell) in state.occupied.iter_mut().enumerate().rev() {
            if let Some(id) = *cell {
                if keep[id] {
                    continue;
                }
                state.addresses[id] = MISSING;
                *cell = None;
            }
            free.push(slot);
        }
        wanted.retain(|&(_, _, id)| state.addresses[id] == MISSING);
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        let mut updates = Vec::new();
        for (pinned, _, id) in wanted {
            if !pinned && updates.len() >= 64 {
                break;
            }
            let Some(slot) = free.pop() else {
                break;
            };
            state.occupied[slot] = Some(id);
            state.addresses[id] = slot as u32 * self.stride;
            updates.push((slot, id));
        }
        updates
    }
    // Dense cuts keep one group per cluster. Under pressure the work
    // list is bounded by the physical slot count instead of source size.
    pub fn resident_groups(&self) -> Option<u32> {
        (self.slots.get() * 4 < self.blocks.len()).then(|| self.slots.get() as u32 * 32)
    }
    pub fn upload(
        &self,
        programs: &super::Programs,
        batch: &mut ComputeBatch,
        atlas: &NativeTexture,
        stats: &mut SceneStats,
    ) -> Recording<(ResourceId, ResourceId)> {
        let mut state = self.current.borrow_mut();
        let first = !state.accepted.as_ref().is_some_and(|a| a.get());
        if first {
            *state = Residency::default();
        }
        state.accepted = Some(batch.acceptance());
        let changes = self.select(&mut state);
        let image = batch.import_texture_inner(atlas, false)?;
        if first {
            // Clear unused slots on the device. Never stage the whole budget
            // just to upload a handful of pinned coarse pages.
            programs.clear(batch, image, self.texels() / WIDTH)?;
        }
        // A queued disk read is not residency. Publish only decoded
        // addresses, so traversal keeps the complete parent cut meanwhile.
        let (mut ready, busy) = super::disk::collect(&mut state.pending)?;
        let mut jobs = Vec::new();
        let mut queued = 0;
        for (slot, id) in changes {
            let block = &self.blocks[id];
            let mut data = match &block.data {
                super::Payload::Memory(_) => block.decode()?,
                super::Payload::Disk(slice) => {
                    if let Some(data) = ready.remove(&id) {
                        data
                    } else {
                        state.occupied[slot] = None;
                        state.addresses[id] = MISSING;
                        // Bound background decode memory even on huge meshes.
                        if !busy && queued < 8 << 20 {
                            jobs.push((id, slice.clone(), block.len));
                            queued += block.len * size_of::<Texel>();
                        }
                        continue;
                    }
                }
            };
            data.resize(data.len().next_multiple_of(WIDTH as usize), [0.; 4]);
            transfer(
                batch,
                image,
                slot as u32 * self.stride / WIDTH,
                &data,
                stats,
            )?;
        }
        if !jobs.is_empty() {
            state.pending = Some(super::disk::queue(jobs));
        }
        stats.resident_bytes += u64::from(self.texels()) * 16;
        stats.virtual_pages += state.occupied.iter().flatten().count();
        stats.compressed_page_bytes += self.compressed;
        let mut data = bytemuck::cast_slice(&state.addresses).to_vec();
        if self.resident_groups().is_some() {
            for slot in &state.occupied {
                let range = slot.map_or([0; 2], |i| self.blocks[i].clusters);
                data.extend_from_slice(bytemuck::bytes_of(&range));
            }
            stats.candidate_bytes += (state.occupied.len() * 8) as u64;
        }
        Ok((image, batch.buffer(data)?))
    }
}
fn transfer(
    batch: &mut ComputeBatch,
    image: ResourceId,
    y: u32,
    data: &[Texel],
    stats: &mut SceneStats,
) -> Recording<()> {
    let rows = data.len() as u32 / WIDTH;
    stats.page_upload_bytes += std::mem::size_of_val(data) as u64;
    let source = batch.float_table([WIDTH, rows], bytemuck::cast_slice(data).to_vec())?;
    batch.copy_texture(TextureCopy {
        source,
        destination: image,
        source_origin: [0; 3],
        destination_origin: [0, y, 0],
        extent: [WIDTH, rows, 1],
    })?;
    Ok(())
}

#[test]
fn pressure_pins_all_roots_and_replaces_only_selected_children() {
    let (v, i) = super::super::tests::grid(128);
    let a = vec![Attributes::default(); v.len()];
    let nodes = super::build::hierarchy(&v, &i, &a, Default::default()).unwrap();
    let pages = Pages::pack(&nodes, &v, &a, 0).unwrap();
    let roots = nodes.iter().filter(|n| n.parents == 0).count();
    assert_eq!(pages.slots.get(), roots);
    assert!(!pages.needs_feedback());
    assert!(roots + 2 <= nodes.len());
    let mut state = Residency::default();
    for request in pages.demands.iter() {
        request.accept(1, true);
    }
    assert_eq!(pages.select(&mut state).len(), roots);
    for (node, addr) in nodes.iter().zip(&state.addresses) {
        assert_eq!(node.parents == 0, *addr != MISSING);
    }
    let mut ids = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parents != 0)
        .map(|(id, _)| id);
    let a = ids.next().unwrap();
    let b = ids.next().unwrap();
    pages.slots.set(roots + 1);
    assert!(pages.needs_feedback());
    pages.demands[a].accept(2, true);
    assert_eq!(pages.select(&mut state), [(roots, a)]);
    pages.demands[b].accept(3, true);
    pages.demands[a].accept(1, true);
    assert_eq!(pages.select(&mut state), [(roots, b)]);
    assert_eq!(state.addresses[a], MISSING);
    assert!(pages.select(&mut state).is_empty());
}
