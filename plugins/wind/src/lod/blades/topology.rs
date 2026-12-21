//! Recover isolated ribbons from directed edges. A face or vertex reorder
//! must not change which components qualify. The first and last rows of
//! a ribbon collapse to the attachment and tip respectively.
use std::collections::{BTreeMap, BTreeSet};

const END: u32 = u32::MAX;

pub(super) struct Fans<'a> {
    indices: &'a [u32],
    head: Vec<u32>,
    next: Vec<u32>,
}

impl<'a> Fans<'a> {
    pub(super) fn new(indices: &'a [u32], vertices: usize) -> Self {
        let mut head = vec![END; vertices];
        let next = indices
            .iter()
            .enumerate()
            .map(|(i, &v)| std::mem::replace(&mut head[v as usize], i as u32))
            .collect();
        Self {
            indices,
            head,
            next,
        }
    }

    fn edges(&self, id: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let mut at = self.head[id as usize];
        std::iter::from_fn(move || {
            if at == END {
                return None;
            }
            let i = at as usize;
            at = self.next[i];
            let t = &self.indices[i - i % 3..];
            Some((t[(i + 1) % 3], t[(i + 2) % 3]))
        })
    }

    fn opposite(&self, a: u32, b: u32) -> Option<u32> {
        let mut sides = self.edges(a).filter_map(|(x, y)| (x == b).then_some(y));
        let third = sides.next()?;
        sides.next().is_none().then_some(third)
    }

    // Each quad has a left and right triangle. Follow the edge opposite
    // the previous row and check both triangles, including shared corners.
    // Stop only when the entire row joins the same end vertex.
    pub(super) fn strip(
        &self,
        root: u32,
        ids: &mut Vec<u32>,
        seen: &mut [u32],
        map: &[u32],
        degree: &[u32],
    ) -> Option<usize> {
        let mut incidence = 0usize;
        let mut push = |id: u32, out: &mut Vec<u32>| {
            let point = map[id as usize] as usize;
            if seen[point] == root {
                return None;
            }
            seen[point] = root;
            let n = self.edges(id).count();
            if n != degree[point] as usize {
                return None;
            }
            incidence += n;
            out.push(id);
            Some(())
        };
        ids.clear();
        push(root, ids)?;
        let mut rim = self.edges(root);
        let (a, b) = rim.next()?;
        if let Some(ab) = rim.next() {
            let mut links = BTreeMap::from([(a, b)]);
            for (u, v) in std::iter::once(ab).chain(rim) {
                if links.insert(u, v).is_some() {
                    return None;
                }
            }
            let incoming = links.values().copied().collect::<BTreeSet<_>>();
            let mut first = *links.keys().find(|&v| !incoming.contains(v))?;
            push(first, ids)?;
            while !links.is_empty() {
                first = links.remove(&first)?;
                push(first, ids)?;
            }
        } else {
            push(a, ids)?;
            push(b, ids)?;
        }
        let width = ids.len() - 1;
        loop {
            let start = ids.len() - width;
            let left = self.opposite(ids[start + 1], ids[start])?;
            push(left, ids)?;
            if (width == 2 && self.opposite(ids[start + 1], left).is_none())
                || (width > 2 && self.opposite(ids[start + 2], ids[start + 1])? == left)
            {
                for j in 3..width {
                    if self.opposite(ids[start + j], ids[start + j - 1])? != left {
                        return None;
                    }
                }
                break;
            }
            for j in 1..width {
                let up = ids[start + j];
                let prior = ids[start + width + j - 1];
                if j > 1 && self.opposite(up, ids[start + j - 1])? != prior {
                    return None;
                }
                push(self.opposite(up, prior)?, ids)?;
            }
        }
        let rows = (ids.len() - 2) / width;
        // All original triangle fans must be closed within this component.
        // Also rejects UV splits and attachments to a neighbouring packet.
        (incidence == 6 * rows * (width - 1)).then_some(width)
    }
}

pub(super) fn triangles(base: u32, width: usize, rows: usize, out: &mut Vec<[u32; 3]>) {
    let w = width as u32;
    for j in 1..w {
        out.push([base, base + j, base + j + 1]);
    }
    let mut a = base + 1;
    for _ in 1..rows {
        for j in 0..w - 1 {
            let v = a + j;
            out.extend([[v, v + w, v + 1], [v + 1, v + w, v + w + 1]]);
        }
        a += w;
    }
    for j in 0..w - 1 {
        out.push([a + j, a + w, a + j + 1]);
    }
}
