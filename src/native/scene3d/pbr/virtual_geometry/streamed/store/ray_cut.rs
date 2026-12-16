//! A ray may hit any side of the mesh. Pick a complete DAG cut independent
//! of the raster visibility list. Each parent span is replaced only if its
//! child is included by every parent, avoiding holes at shared boundaries.
use super::super::{Payload, disk};
use super::{Attributes, MISSING, Pages, Rc, RefCell, Result, Vertex, invalid};
use crate::native::scene3d::{Mesh, NativeContext};
use std::rc::Weak;

/// Decoded pages are consumed in bounded batches. Never expose an incomplete
/// cut, even when the camera moves or another viewport has a different budget.
#[derive(Default)]
struct Assembly {
    pending: Option<disk::Pending>,
    pages: Vec<usize>,
    next: usize,
    vertices: Vec<Vertex>,
    attributes: Vec<Attributes>,
    indices: Vec<u32>,
}

pub(super) struct Cut {
    error: f32,
    bytes: usize,
    live: RefCell<Weak<Mesh>>,
    loading: RefCell<Assembly>,
}
impl Pages {
    fn ranges(&self, id: usize, depth: usize) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        let [first, n] = self.blocks[id].clusters;
        self.clusters[first as usize..(first + n) as usize]
            .iter()
            .filter(move |c| c[1] == MISSING || self.blocks[c[1] as usize].depth < depth)
            .map(|c| c[2] as usize..(c[2] + c[3]) as usize)
    }
    fn included(&self, depth: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.blocks.len()).filter(move |&i| {
            self.blocks[i].depth >= depth && self.ranges(i, depth).next().is_some()
        })
    }
    pub(in crate::native::scene3d::pbr::virtual_geometry::streamed) fn ray_mesh(
        &self,
        ctx: &NativeContext,
        tolerance: f32,
        budget: usize,
        visited: &mut rustc_hash::FxHashMap<usize, Rc<Mesh>>,
    ) -> Result<Option<Rc<Mesh>>> {
        if tolerance == 0. && budget == usize::MAX && !self.disk_backed {
            return Ok(None);
        }
        let cuts = self.cuts.get_or_init(|| {
            (0..self.levels.len())
                .map(|depth| {
                    let mut error = 0f32;
                    let mut bytes = 0;
                    for i in self.included(depth) {
                        error = error.max(f32::from_bits(self.graph[12 * i + 3]));
                        bytes += self.blocks[i].len * 16;
                    }
                    Cut {
                        error,
                        bytes,
                        live: RefCell::default(),
                        loading: RefCell::default(),
                    }
                })
                .collect()
        });
        let quality = cuts
            .iter()
            .rposition(|c| tolerance > 0. && c.error <= tolerance)
            .unwrap_or(0);
        // Roots are the minimum residency even under a zero-byte request.
        let depth = (quality..cuts.len())
            .find(|&d| cuts[d].bytes <= budget)
            .unwrap_or(cuts.len() - 1);
        if depth == 0 && budget == usize::MAX && !self.disk_backed {
            return Ok(None);
        }
        // Poll once per level per scene snapshot. Instances sharing the mesh
        // must not receive different topology based on worker completion time.
        let key = std::ptr::from_ref(&cuts[depth]) as usize;
        if let Some(chosen) = visited.get(&key) {
            return Ok(Some(Rc::clone(chosen)));
        }
        for d in depth..cuts.len() {
            let cut = &cuts[d];
            let mut chosen = cut.live.borrow().upgrade();
            if chosen.is_none() && (d == depth || d + 1 == cuts.len()) {
                chosen = self.advance(ctx, d, cut)?;
            }
            if let Some(mesh) = chosen {
                visited.insert(key, Rc::clone(&mesh));
                return Ok(Some(mesh));
            }
        }
        Err(invalid("missing resident root cut"))
    }
    fn advance(&self, ctx: &NativeContext, depth: usize, cut: &Cut) -> Result<Option<Rc<Mesh>>> {
        let mut state = std::mem::take(&mut *cut.loading.borrow_mut());
        let (mut ready, busy) =
            disk::collect(&mut state.pending).map_err(|e| invalid(&e.to_string()))?;
        if !busy {
            if state.pages.is_empty() {
                state.pages = self.included(depth).collect();
            }
            while let Some(&id) = state.pages.get(state.next) {
                let data = match &self.blocks[id].data {
                    Payload::Memory(_) => self.blocks[id]
                        .decode()
                        .map_err(|e| invalid(&e.to_string()))?,
                    Payload::Disk(_) => {
                        let Some(page) = ready.remove(&id) else {
                            let mut jobs = Vec::new();
                            let mut bytes = 0;
                            for &i in &state.pages[state.next..] {
                                let block = &self.blocks[i];
                                if let Payload::Disk(slice) = &block.data {
                                    jobs.push((i, slice.clone(), block.len));
                                    bytes += block.len * 16;
                                    if bytes >= 8 << 20 {
                                        break;
                                    }
                                }
                            }
                            state.pending = Some(disk::queue(jobs));
                            break;
                        };
                        page
                    }
                };
                let Assembly {
                    vertices,
                    attributes,
                    indices,
                    ..
                } = &mut state;
                let mut ids = rustc_hash::FxHashMap::default();
                for k in self.ranges(id, depth).flatten() {
                    for &offset in &data[k][..3] {
                        let pos = k + offset as usize;
                        let v = data
                            .get(pos..pos + 6)
                            .ok_or_else(|| invalid("invalid triangle page offset"))?;
                        let index = *ids.entry(pos).or_insert_with(|| {
                            let next = vertices.len() as u32;
                            vertices.push(Vertex {
                                position: [v[0][0], v[0][1], v[0][2]],
                                normal: [v[1][0], v[1][1], v[1][2]],
                                uv: [v[2][0], v[2][1]],
                            });
                            attributes.push(Attributes {
                                tangent: v[3],
                                color: v[4],
                                extra_uv: [
                                    [v[2][2], v[2][3]],
                                    [v[5][0], v[5][1]],
                                    [v[5][2], v[5][3]],
                                ],
                            });
                            next
                        });
                        indices.push(index);
                    }
                }
                state.next += 1;
            }
        }
        if state.pending.is_some() {
            *cut.loading.borrow_mut() = state;
            return Ok(None);
        }
        let mesh = Rc::new(Mesh::with_attributes(
            ctx,
            &state.vertices,
            &state.indices,
            &state.attributes,
        )?);
        *cut.live.borrow_mut() = Rc::downgrade(&mesh);
        Ok(Some(mesh))
    }
}
