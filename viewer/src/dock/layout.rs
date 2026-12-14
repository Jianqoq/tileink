//! A split owns its divider. Detaching a native tool preserves its dormant
//! leaf, so closing the window restores the exact tab group and split.
use crate::preferences::Preferences;
use anyhow::Result;
use serde::{Deserialize, Serialize};
pub(super) const STAGE: usize = 3;
const WIDTH: [f32; 4] = [252., 348., 408., 400.];
const HEIGHT: [f32; 4] = [520., 576., 192., 300.];
const MIN: [f32; 4] = [216., 308., 255., 300.];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Area(pub f32, pub f32, pub f32, pub f32);
impl Area {
    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.0 && x <= self.0 + self.2 && y >= self.1 && y <= self.1 + self.3
    }
    pub fn insets(self, (w, h): (f32, f32)) -> [f32; 4] {
        [
            self.0,
            (w - self.0 - self.2).max(0.),
            self.1,
            (h - self.1 - self.3).max(0.),
        ]
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Placement {
    pub area: Area,
    pub show: bool,
    pub tabs: [bool; 3],
    pub grips: [Option<bool>; 2],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Node {
    Stack(Vec<usize>),
    Split {
        vertical: bool,
        end: bool,
        extent: f32,
        parts: Box<[Node; 2]>,
    },
}
impl Node {
    fn leaf(i: usize) -> Self {
        Self::Stack(vec![i])
    }
    fn split(self, i: usize, vertical: bool, end: bool) -> Self {
        let mut parts = [Self::leaf(i), self];
        if end {
            parts.swap(0, 1);
        }
        Self::Split {
            vertical,
            end,
            extent: if vertical {
                HEIGHT[i].min(240.)
            } else {
                WIDTH[i]
            },
            parts: Box::new(parts),
        }
    }
    fn find(&mut self, i: usize) -> Option<&mut Self> {
        match self {
            Self::Stack(ids) if !ids.contains(&i) => None,
            Self::Stack(_) => Some(self),
            Self::Split { parts, .. } => parts.iter_mut().find_map(|p| p.find(i)),
        }
    }
    fn remove(&mut self, i: usize) -> bool {
        match self {
            Self::Stack(ids) => {
                ids.retain(|&x| x != i);
                return ids.is_empty();
            }
            Self::Split { parts, .. } => {
                for k in 0..2 {
                    if parts[k].remove(i) {
                        *self = std::mem::replace(&mut parts[1 - k], Self::Stack(vec![]));
                        break;
                    }
                }
            }
        }
        false
    }
    fn valid(&self, seen: &mut [bool; 4]) -> bool {
        match self {
            Self::Stack(ids) => {
                !ids.is_empty()
                    && (!ids.contains(&STAGE) || ids.len() == 1)
                    && ids
                        .iter()
                        .all(|&id| id <= STAGE && !std::mem::replace(&mut seen[id], true))
            }
            Self::Split { parts, extent, .. } => {
                (96. ..=4096.).contains(extent) && parts.iter().all(|n| n.valid(seen))
            }
        }
    }
    fn minimum(&self, external: &[bool; 4]) -> Option<[f32; 2]> {
        match self {
            Self::Stack(ids) => ids
                .iter()
                .filter(|&&id| !external[id])
                .map(|&id| [MIN[id], if id == STAGE { 184. } else { 144. }])
                .reduce(|a, b| [a[0].max(b[0]), a[1].max(b[1])]),
            Self::Split {
                parts, vertical, ..
            } => {
                let a = parts[0].minimum(external);
                let b = parts[1].minimum(external);
                match (a, b) {
                    (Some(a), Some(b)) => Some(std::array::from_fn(|i| {
                        if i == usize::from(*vertical) {
                            a[i] + b[i] + 1.
                        } else {
                            a[i].max(b[i])
                        }
                    })),
                    _ => a.or(b),
                }
            }
        }
    }
    fn arrange(&self, external: &[bool; 4], frame: Placement, out: &mut [Placement; 4]) {
        match self {
            Self::Stack(ids) => {
                let Some(&active) = ids.iter().find(|&&i| !external[i]) else {
                    return;
                };
                out[active] = frame;
                for &id in ids {
                    if id < STAGE && id != active && !external[id] {
                        out[active].tabs[id] = true;
                    }
                }
            }
            Self::Split {
                parts,
                vertical,
                end,
                extent,
            } => {
                let (Some(a), Some(b)) = (parts[0].minimum(external), parts[1].minimum(external))
                else {
                    for part in parts.iter() {
                        part.arrange(external, frame, out);
                    }
                    return;
                };
                let Area(x, y, w, h) = frame.area;
                let axis = usize::from(*vertical);
                let total = ((if *vertical { h } else { w }) - 1.).max(0.);
                let size = if total < a[axis] + b[axis] {
                    total * a[axis] / (a[axis] + b[axis])
                } else {
                    (if *end { total - extent } else { *extent }).clamp(a[axis], total - b[axis])
                }
                .round()
                .min(total);
                let pair = if *vertical {
                    [Area(x, y, w, size), Area(x, y + size + 1., w, total - size)]
                } else {
                    [Area(x, y, size, h), Area(x + size + 1., y, total - size, h)]
                };
                for (k, part) in parts.iter().enumerate() {
                    let mut child = frame;
                    child.area = pair[k];
                    child.grips[axis] = Some(k == 1);
                    part.arrange(external, child, out)
                }
            }
        }
    }
    // Consume each delta at the nearest visible divider on that axis.
    fn resize(&mut self, external: &[bool; 4], id: usize, delta: &mut [f32; 2]) -> bool {
        match self {
            Self::Stack(ids) => ids.contains(&id),
            Self::Split {
                parts,
                vertical,
                extent,
                end,
            } => {
                for k in 0..2 {
                    if parts[k].resize(external, id, delta) {
                        if parts[1 - k].minimum(external).is_some() {
                            let d = std::mem::take(&mut delta[usize::from(*vertical)]);
                            *extent = (*extent + if *end { -d } else { d }).clamp(96., 4096.);
                        }
                        return true;
                    }
                }
                false
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Layout {
    root: Node,
    pub floats: [Option<[f32; 4]>; 3],
    external: [bool; 4],
    pub monitors: [Option<[i32; 4]>; 3],
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            root: Node::leaf(STAGE)
                .split(2, true, true)
                .split(1, false, true)
                .split(0, false, false),
            floats: Default::default(),
            external: [false; 4],
            monitors: Default::default(),
        }
    }
}
impl Layout {
    pub fn external(&self, i: usize) -> bool {
        self.external[i]
    }
    pub fn detach(&mut self, i: usize, on: bool) {
        self.external[i] = on;
        if !on {
            self.activate(i);
        }
    }
    pub fn activate(&mut self, i: usize) {
        if let Some(Node::Stack(ids)) = self.root.find(i) {
            ids.retain(|&x| x != i);
            ids.insert(0, i);
        }
    }
    pub fn valid(&self) -> bool {
        let mut seen = [false; 4];
        !self.external[STAGE]
            && self.root.valid(&mut seen)
            && self.floats.iter().enumerate().all(|(i, p)| match p {
                Some([x, y, w, h]) => {
                    !seen[i]
                        && (0. ..=1.).contains(x)
                        && (0. ..=1.).contains(y)
                        && (MIN[i]..=4096.).contains(w)
                        && (144. ..=4096.).contains(h)
                }
                None => seen[i],
            })
            && seen[STAGE]
            && self.monitors.iter().flatten().all(|&[x, y, w, h]| {
                x.unsigned_abs() < 100000
                    && y.unsigned_abs() < 100000
                    && (200..=16384).contains(&w)
                    && (120..=16384).contains(&h)
            })
    }
    pub fn arrange(&self, (w, h): (f32, f32)) -> [Placement; 4] {
        let mut out = Default::default();
        self.root.arrange(
            &self.external,
            Placement {
                show: true,
                area: Area(0., 0., w, h),
                ..Default::default()
            },
            &mut out,
        );
        for (i, f) in self.floats.iter().enumerate() {
            if let Some([x, y, width, height]) = *f
                && !self.external[i]
            {
                let area = Area(
                    ((w - width).max(0.) * x).round(),
                    ((h - height).max(0.) * y).round(),
                    w.min(width),
                    h.min(height),
                );
                out[i] = Placement {
                    area,
                    show: true,
                    ..Default::default()
                };
            }
        }
        out
    }
    pub fn resize(&mut self, i: usize, dx: f32, dy: f32) {
        if let Some([_, _, w, h]) = &mut self.floats[i] {
            *w = (*w + dx).clamp(MIN[i], 4096.);
            *h = (*h + dy).clamp(144., 4096.);
        } else {
            self.root.resize(&self.external, i, &mut [dx, dy]);
        }
    }
    pub fn drop_at(&mut self, i: usize, x: f32, y: f32, size: (f32, f32)) {
        let rects = self.arrange(size);
        let target = rects.iter().enumerate().find(|(j, r)| {
            *j != i && r.show && (*j == STAGE || self.floats[*j].is_none()) && r.area.contains(x, y)
        });
        self.root.remove(i);
        if let Some((j, r)) = target {
            let Area(l, t, w, h) = r.area;
            let dx = (x - l).min(l + w - x);
            let dy = (y - t).min(t + h - y);
            let vertical = dy < dx;
            let node = self.root.find(j).expect("visible dock");
            if dx < 64f32.min(w * 0.22) || dy < 54f32.min(h * 0.22) {
                let end = if vertical {
                    y > t + h / 2.
                } else {
                    x > l + w / 2.
                };
                *node = std::mem::replace(node, Node::Stack(vec![])).split(i, vertical, end);
                self.floats[i] = None;
                return;
            }
            if j != STAGE
                && let Node::Stack(ids) = node
            {
                ids.insert(0, i);
                self.floats[i] = None;
                return;
            }
        }
        let [_, _, w, h] = self.floats[i].unwrap_or([0., 0., WIDTH[i], HEIGHT[i]]);
        self.floats[i] = Some([
            ((x - w / 2.) / (size.0 - w).max(1.)).clamp(0., 1.),
            ((y - 18.) / (size.1 - h).max(1.)).clamp(0., 1.),
            w,
            h,
        ]);
    }
    pub fn save(&self) -> Result<()> {
        if let Some(p) = Preferences::path() {
            let dir = p.parent().unwrap();
            std::fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut temp, self)?;
            temp.persist(dir.join("workspace.json"))?;
        }
        Ok(())
    }
    pub fn load() -> Option<Self> {
        let path = Preferences::path()?.with_file_name("workspace.json");
        let l: Self = serde_json::from_reader(std::fs::File::open(path).ok()?).ok()?;
        l.valid().then_some(l)
    }
}
#[test]
fn recursive_split_stack_detach_and_recover() {
    let mut l = Layout::default();
    let size = (1440., 800.);
    l.drop_at(0, 1240., 340., size);
    assert!(l.arrange(size)[0].tabs[1]);
    l.activate(1);
    assert!(l.arrange(size)[1].tabs[0]);
    l.detach(1, true);
    assert!(l.arrange(size)[0].show);
    l.detach(1, false);
    l.drop_at(1, 580., 5., size);
    let a = l.arrange(size);
    assert!(a[1].area.1 < a[3].area.1);
    l.resize(1, 0., 50.);
    assert!(l.arrange(size)[1].area.3 > a[1].area.3);
    assert!(l.valid());
    assert_eq!(
        l,
        serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap()
    );
    l.root = Node::Stack(vec![0, 0, 1, 2, 3]);
    assert!(!l.valid());
}
#[test]
fn tiny_workspace_never_yields_negative_areas_and_bad_floats_are_rejected() {
    let mut l = Layout::default();
    l.drop_at(0, 610., 260., (1440., 800.));
    assert!(l.valid());
    for p in l.arrange((35., 5.)) {
        assert!(p.area.2 >= 0. && p.area.3 >= 0.);
    }
    l.floats[0].as_mut().unwrap()[2] = f32::NAN;
    assert!(!l.valid());
}
