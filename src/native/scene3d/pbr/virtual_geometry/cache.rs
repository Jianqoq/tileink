//! One generation per scene submission, even when a mesh is instanced.
//! Budget is for refinements only. Roots remain available under any budget.
use super::{
    NativeContext, NativeError, Resident, SceneStats, graphics, invalid,
    store::{Pending, Store},
};
use std::{collections::VecDeque, rc::Rc, sync::mpsc::TryRecvError};

pub(super) struct Cache {
    pub tick: u64,
    frame: Option<u64>,
    source: Rc<graphics::Geometry>,
    remaining: usize,
    pub pages: Vec<Option<Resident>>,
    pending: Vec<Option<(u64, Pending)>>,
    // Only inspect expiring reservations, even for an entirely hidden mesh.
    deadlines: VecDeque<(u64, usize)>,
    resident: usize,
    /// Includes reservations for queued reads, excludes roots and in-flight retired buffers.
    used: usize,
    budget: usize,
}
impl Cache {
    pub fn new(n: usize, budget: usize, source: Rc<graphics::Geometry>) -> Self {
        Self {
            tick: 0,
            frame: None,
            source,
            remaining: 0,
            pages: std::iter::repeat_with(|| None).take(n).collect(),
            pending: std::iter::repeat_with(|| None).take(n).collect(),
            deadlines: VecDeque::new(),
            resident: 0,
            used: 0,
            budget,
        }
    }
    pub fn begin(&mut self, frame: u64, store: &Store, stats: &mut SceneStats) {
        if self.frame == Some(frame) {
            return;
        }
        self.frame = Some(frame);
        self.tick += 1;
        self.remaining = 64;
        stats.compressed_page_bytes += store.compressed as u64;
        stats.resident_bytes += self.resident as u64;
        while let Some(&(start, id)) = self.deadlines.front() {
            if self.tick - start <= 8 {
                break;
            }
            self.deadlines.pop_front();
            // Completed reads and newer requests can reuse this page ID.
            if self.pending[id].as_ref().is_some_and(|(t, _)| *t == start) {
                self.pending[id] = None;
                self.used -= store.bytes(id);
            }
        }
    }
    pub fn fetch(
        &mut self,
        id: usize,
        store: &Store,
        root: bool,
        ctx: &NativeContext,
        stats: &mut SceneStats,
    ) -> Result<bool, NativeError> {
        if let Some(p) = &mut self.pages[id] {
            p.last = self.tick;
            return Ok(true);
        }
        let bytes = store.bytes(id);
        let data = if root {
            store.root(id).map_err(|e| invalid(&e))?
        } else {
            if self.remaining == 0 {
                return Ok(false);
            }
            if let Some((_, rx)) = &self.pending[id] {
                match rx.try_recv() {
                    Ok(Ok(data)) => {
                        self.pending[id] = None;
                        data
                    }
                    Err(TryRecvError::Empty) => return Ok(false),
                    failure => {
                        self.pending[id] = None;
                        self.used -= bytes;
                        return Err(invalid(&match failure {
                            Ok(Err(e)) => e,
                            _ => "geometry decoder disconnected".into(),
                        }));
                    }
                }
            } else {
                if bytes > self.budget.saturating_sub(self.used) {
                    return Ok(false);
                }
                self.used += bytes;
                self.remaining -= 1;
                self.pending[id] = Some((self.tick, store.request(id)));
                self.deadlines.push_back((self.tick, id));
                return Ok(false);
            }
        };
        let geometry = ctx
            .adapter
            .upload_indices(&self.source, bytemuck::cast_slice(&data))
            .map_err(|e| {
                if !root {
                    self.used -= bytes;
                }
                NativeError::Recording(e)
            })?;
        if !root {
            self.remaining -= 1;
        }
        self.pages[id] = Some(Resident {
            geometry: Rc::new(geometry),
            last: self.tick,
            bytes,
            root,
        });
        self.resident += bytes;
        stats.page_upload_bytes += bytes as u64;
        stats.resident_bytes += bytes as u64;
        Ok(true)
    }
    pub const fn limit(&self) -> usize {
        self.budget
    }
    pub fn pending(&self, id: usize) -> bool {
        self.pending[id].is_some()
    }
    /// Retain the working set through rapid camera turns. Only an actual
    /// request under pressure can evict pages, oldest first. Protect the
    /// current and previous generations. One read now covers every piece
    /// produced by the same simplification, including shared pages.
    pub fn room(&mut self, id: usize, store: &Store, stats: &mut SceneStats) -> bool {
        if self.pages[id].is_some() || self.pending(id) {
            return true;
        }
        let request = store.bytes(id);
        let free = self.budget.saturating_sub(self.used);
        if request <= free {
            return true;
        }
        let mut candidates = Vec::new();
        let mut eligible = free;
        for (i, item) in self.pages.iter().enumerate() {
            if let Some(p) = item
                && !p.root
                && self.tick - p.last > 1
            {
                candidates.push((p.last, i));
                eligible += p.bytes;
            }
        }
        if request > eligible {
            return false;
        }
        candidates.sort_unstable();
        for (_, i) in candidates {
            if let Some(old) = self.pages[i].take() {
                self.resident -= old.bytes;
                stats.resident_bytes -= old.bytes as u64;
                self.used -= old.bytes;
            }
            if self.budget - self.used >= request {
                break;
            }
        }
        true
    }
}
