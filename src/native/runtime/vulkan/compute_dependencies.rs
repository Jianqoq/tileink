//! Compute barriers are only required across RAW, WAR and WAW edges.

use crate::native::runtime::compute::{Pass, Resource};

pub(super) struct Dependencies {
    access: Vec<u8>,
    indirect: bool,
}

pub(super) struct Edge {
    pub wait: bool,
    pub after_indirect: bool,
}

impl Dependencies {
    pub(super) fn new(resources: usize) -> Self {
        Self {
            access: vec![0; resources],
            indirect: false,
        }
    }

    pub(super) fn dispatch(&mut self, pass: &Pass, resources: &[Resource]) -> Edge {
        // Imports are interned. A descriptor table aliases its images, not
        // a separate GPU allocation. Preserve the individual IDs for hazards.
        let views = pass.bindings.iter().flat_map(|(binding, id)| {
            let ids = match &resources[id.index()] {
                Resource::TextureTable(images) => images.as_slice(),
                _ => std::slice::from_ref(id),
            };
            ids.iter()
                .map(move |image| (image.index(), binding.kind.writable()))
        });
        self.order(
            views.chain(pass.dispatch_args.map(|(id, _)| (id.index(), false))),
            pass.dispatch_args.is_some(),
        )
    }

    fn order(
        &mut self,
        uses: impl IntoIterator<Item = (usize, bool)> + Clone,
        indirect: bool,
    ) -> Edge {
        const READ: u8 = 1;
        const WRITE: u8 = 2;
        // An indirect consumer needs the earlier compute write made visible
        // to DRAW_INDIRECT even if a compute-only dependency intervened.
        let wait = indirect
            || uses.clone().into_iter().any(|(id, write)| {
                let prior = self.access[id];
                prior == WRITE || (write && prior == READ)
            });
        let after_indirect = self.indirect;
        if wait {
            // One global dependency retires the complete preceding group.
            self.access.fill(0);
            self.indirect = false;
        }
        self.indirect |= indirect;
        for (id, write) in uses {
            self.access[id] = if write { WRITE } else { READ };
        }
        Edge {
            wait,
            after_indirect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_dispatches_and_shared_readers_can_overlap() {
        let mut tracking = Dependencies::new(5);
        assert!(!tracking.order([(0, false), (1, true)], false).wait);
        assert!(!tracking.order([(0, false), (2, true)], false).wait);
        assert!(tracking.order([(1, false), (3, true)], false).wait);
        // The global compute barrier also covered dispatch two.
        assert!(!tracking.order([(2, false)], false).wait);
        assert!(tracking.order([(1, true)], false).wait);
        assert!(tracking.order([(1, true)], false).wait);
    }

    #[test]
    fn argument_consumption_orders_both_producer_and_following_overwrite() {
        let mut tracking = Dependencies::new(3);
        tracking.order([(0, true)], false);
        tracking.order([(0, false)], false);
        // A compute-only barrier never covers DRAW_INDIRECT.
        assert!(tracking.order([(0, false), (1, true)], true).wait);
        assert!(!tracking.order([(2, true)], false).wait);
        let guard = tracking.order([(0, true)], false);
        assert!(guard.wait && guard.after_indirect);
    }
}
