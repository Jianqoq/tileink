//! Keep placements independent even when their page IDs cannot fit in
//! the TLAS. Only rigid meshes can share an index selection this way.
use super::super::Bounds;
use super::{FxHashMap, Mesh, Rc, Request, Scene, Source, protected};
use glam::Mat4;

type Groups = FxHashMap<*const Source, Group>;

pub(super) struct Packing {
    pub limit: usize,
    pub certain: bool,
    groups: Groups,
}

impl Packing {
    pub fn inspect(scene: &Scene<'_>, vp: Mat4, size: [u32; 2], capacity: usize) -> Self {
        let limit = (capacity / scene.instances.len().max(1)).max(1);
        let mut groups = Groups::default();
        let mut spare = capacity.saturating_sub(scene.instances.len());
        let mut certain = false;
        for item in scene.instances {
            let chain = item.geometry;
            let Some(source) = chain.original.lod_source() else {
                continue;
            };
            if chain.stream.is_some()
                || source.nodes.len() <= limit
                || scene.materials.get(item.material).is_none_or(protected)
            {
                continue;
            }
            let group = groups
                .entry(Rc::as_ptr(source))
                .or_insert_with(|| Group::new(source));
            group.placements += 1;
            // A closed child proves this is a reduced cut. Each root
            // containing an original span then needs its own page, even
            // if every other refinement happens to disappear. This is a
            // lower bound, so it cannot force packing on a view that fits.
            if !certain
                && group.mandatory > 1
                && let Some(scale) = group.scale(vp * item.model, size)
                && group.terminal_error * scale <= scene.max_error_pixels
            {
                if let Some(left) = spare.checked_sub(group.mandatory - 1) {
                    spare = left;
                } else {
                    certain = true;
                }
            }
        }
        groups.retain(|_, g| g.placements > 1);
        Self {
            limit,
            certain,
            groups,
        }
    }

    pub fn group(&mut self, source: &Rc<Source>) -> Option<&mut Group> {
        self.groups.get_mut(&Rc::as_ptr(source))
    }
}

pub(super) struct Group {
    bounds: Bounds,
    placements: usize,
    mandatory: usize,
    terminal_error: f32,
    // At most one cut per factor of two in index count. A more demanding
    // member of the same band replaces the request in place.
    bands: FxHashMap<u32, (f32, usize)>,
    scales: FxHashMap<u32, Option<usize>>,
}

impl Group {
    fn new(source: &Source) -> Self {
        let mut bounds = source.nodes[0].bounds;
        let mut mandatory = 0;
        let mut terminal_error = f32::INFINITY;
        for node in &source.nodes {
            bounds = bounds.union(node.bounds);
            if node.parents == 0 {
                mandatory += usize::from(node.clusters.iter().any(|c| c.finer.is_none()));
            } else if node.clusters.iter().all(|c| c.finer.is_none()) {
                terminal_error = terminal_error.min(node.error);
            }
        }
        Self {
            bounds,
            placements: 0,
            mandatory,
            terminal_error,
            bands: FxHashMap::default(),
            scales: FxHashMap::default(),
        }
    }

    fn scale(&self, clip: Mat4, size: [u32; 2]) -> Option<f32> {
        // Partial visibility cannot certify offscreen occluders. Exact
        // instances bypass the groups instead of refining distant copies.
        if !clip.is_finite() || !self.bounds.inside(clip) {
            return None;
        }
        self.bounds
            .projected_scale(clip, size)
            .filter(|s| s.is_finite())
    }

    pub fn select<'a>(
        &mut self,
        source: &'a Rc<Source>,
        mesh: &'a Mesh,
        clip: Mat4,
        size: [u32; 2],
        pixels: f32,
        requests: &mut Vec<Request<'a>>,
    ) -> Option<usize> {
        let scale = self.scale(clip, size)?;
        // Round a nonnegative scale UP to the next power of two. All pages
        // are tested against this whole-object upper bound, so successive
        // requests are nested and can never loosen a projection constraint.
        let key = scale
            .to_bits()
            .next_multiple_of(1 << (f32::MANTISSA_DIGITS - 1));
        if let Some(&choice) = self.scales.get(&key) {
            return choice;
        }
        let scale = f32::from_bits(key);
        let mut open: Vec<_> = source
            .nodes
            .iter()
            .map(|node| {
                let error = node.error * scale;
                !error.is_finite() || error > pixels
            })
            .collect();
        let choice = if source.close_parents(&mut open) {
            let indices: usize = source.cut(&open).0.iter().map(|c| c.count as usize).sum();
            // The exact mesh owns the top band. Every remaining band costs
            // at most 1/2, 1/4, ... of it, even if all are live at once.
            if let Some(band) = band(source.full_count, indices) {
                let (upper, slot) = self.bands.entry(band).or_insert_with(|| {
                    let slot = requests.len();
                    requests.push(Request {
                        source,
                        mesh,
                        posed: false,
                        packed: true,
                        open: None,
                    });
                    (0., slot)
                });
                if scale > *upper || requests[*slot].open.is_none() {
                    requests[*slot].open = Some(open);
                    *upper = scale;
                }
                Some(*slot)
            } else {
                None
            }
        } else {
            None
        };
        self.scales.insert(key, choice);
        choice
    }
}

fn band(full: usize, selected: usize) -> Option<u32> {
    let level = full.checked_div(selected)?.checked_ilog2()?;
    (level != 0).then_some(level)
}

#[test]
fn shared_bands_leave_room_for_the_exact_mesh() {
    for count in [1, 2, 71, 128, 513] {
        assert_eq!(band(count, 0), None);
        assert_eq!(band(count, count), None);
        let mut costs = FxHashMap::default();
        for n in 1..=count {
            if let Some(band) = band(count, n) {
                costs.insert(band, n);
            }
        }
        assert!(costs.values().sum::<usize>() < count);
    }
}
