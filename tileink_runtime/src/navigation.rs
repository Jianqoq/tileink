//! A single-valued surface navmesh. Each retained quad uses the terrain's
//! exact two triangles. Both slopes must be walkable. Shared grid edges
//! form portals, so corner-only neighbors never become shortcuts.
mod behavior;
use crate::terrain::Terrain;
use anyhow::{Result, ensure};
pub(crate) use behavior::install;
pub use behavior::{
    AgentTrace, Brain, Decision, Navigation, Obstacle, Trace, TraceLog, WalkSurface, Walker,
};
use glam::{Vec2, Vec3};
use std::{cmp::Reverse, collections::BinaryHeap, sync::Arc};
#[derive(Clone, Copy, Debug)]
pub struct Disc {
    pub center: Vec2,
    pub radius: f32,
}
impl Disc {
    pub fn blocks(self, a: Vec2, b: Vec2, clearance: f32) -> bool {
        let d = b - a;
        let t = ((self.center - a).dot(d) / d.length_squared().max(1e-12)).clamp(0., 1.);
        self.center.distance_squared(a + d * t) < (self.radius + clearance).powi(2)
    }
}
pub struct NavMesh {
    pub terrain: Arc<Terrain>,
    pub origin: Vec3,
    n: usize,
    step: f32,
    walkable: Vec<bool>,
    clearance: f32,
}
impl NavMesh {
    /// Bake a static translated terrain, excluding steep faces, cliffs and
    /// clearance along mesh edges. Moving discs are supplied at query time.
    pub fn bake(
        terrain: Arc<Terrain>,
        origin: Vec3,
        slope_degrees: f32,
        clearance: f32,
    ) -> Result<Self> {
        terrain.validate()?;
        ensure!(
            origin.is_finite()
                && (0. ..=89.).contains(&slope_degrees)
                && clearance.is_finite()
                && clearance >= 0.
                && clearance < terrain.span() * 0.5,
            "invalid navigation settings"
        );
        let n = terrain.side() - 1;
        let step = terrain.span() / n as f32;
        let mut mesh = Self {
            origin,
            step,
            n,
            terrain,
            walkable: vec![false; n * n],
            clearance,
        };
        let max = (slope_degrees.to_radians().tan() * step).powi(2);
        for i in 0..n * n {
            // Read the same integer samples as the terrain mesh. Translating
            // a world-space corner back to local floats can cross the border.
            let h = |x: usize, z: usize| mesh.terrain.at(i % n + x, i / n + z);
            let [a, b, c, d] = [h(0, 0), h(1, 0), h(0, 1), h(1, 1)];
            mesh.walkable[i] =
                ((b - a).powi(2) + (c - a).powi(2)).max((d - c).powi(2) + (d - b).powi(2)) <= max;
        }
        // Exact squared distance to the closest rejected cell via two
        // separable passes. Bound the cost even for a very large agent.
        if clearance > 0. {
            let mut dist = vec![f32::INFINITY; n * n];
            for z in 0..n {
                let row = z * n;
                for x in 0..n {
                    if !mesh.walkable[row + x] {
                        dist[row + x] = 0.;
                    } else if x > 0 {
                        dist[row + x] = dist[row + x - 1] + 1.;
                    }
                }
                for x in (0..n - 1).rev() {
                    dist[row + x] = dist[row + x].min(dist[row + x + 1] + 1.);
                }
            }
            let r = clearance / step;
            for z in 0..n {
                for x in 0..n {
                    let margin = x.min(z).min(n - 1 - x).min(n - 1 - z);
                    mesh.walkable[z * n + x] = margin as f32 >= r
                        && (z.saturating_sub(r.ceil() as usize)
                            ..=(z + r.ceil() as usize).min(n - 1))
                            .all(|j| {
                                let dx = (dist[j * n + x] - 1.).max(0.);
                                let dz = (j.abs_diff(z) as f32 - 1.).max(0.);
                                dx * dx + dz * dz >= r * r
                            });
                }
            }
        }
        Ok(mesh)
    }
    fn offset(&self) -> Vec2 {
        Vec2::new(self.origin.x, self.origin.z)
    }
    fn center(&self, i: usize) -> Vec2 {
        self.offset()
            + (Vec2::new((i % self.n) as f32, (i / self.n) as f32)
                + Vec2::splat(0.5 - self.n as f32 * 0.5))
                * self.step
    }
    fn grid(&self, p: Vec2) -> Vec2 {
        (p - self.offset()) / self.step + Vec2::splat(self.n as f32 * 0.5)
    }
    fn cell(&self, p: Vec2) -> Option<usize> {
        let u = self.grid(p);
        if !u.is_finite() || u.min_element() < 0. || u.max_element() >= self.n as f32 {
            return None;
        }
        let i = u.y as usize * self.n + u.x as usize;
        self.walkable[i].then_some(i)
    }
    pub fn ground(&self, p: Vec2) -> Option<Vec3> {
        Some(Vec3::new(
            p.x,
            self.terrain.elevation(p - self.offset())? + self.origin.y,
            p.y,
        ))
    }
    pub fn patches(&self) -> impl Iterator<Item = [Vec3; 4]> + '_ {
        self.walkable
            .iter()
            .enumerate()
            .filter(|(_, ok)| **ok)
            .map(|(i, _)| {
                [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(dx, dz)| {
                    let (x, z) = (i % self.n + dx, i / self.n + dz);
                    let p = self.terrain.point(x, z);
                    self.origin + Vec3::new(p.x, self.terrain.at(x, z), p.y)
                })
            })
    }
    /// Supercover traversal. Inspect both neighbors on a corner crossing.
    pub fn clear(&self, a: Vec2, b: Vec2, obstacles: &[Disc]) -> bool {
        if self.cell(a).is_none()
            || self.cell(b).is_none()
            || obstacles.iter().any(|d| d.blocks(a, b, self.clearance))
        {
            return false;
        }
        let start = self.grid(a);
        let end = self.grid(b);
        let mut pos = start.floor().as_ivec2();
        let last = end.floor().as_ivec2();
        let dir = end - start;
        let sign = dir.signum().as_ivec2();
        let mut step = Vec2::splat(f32::INFINITY);
        let mut next = step;
        for i in 0..2 {
            if dir[i] != 0. {
                step[i] = dir[i].abs().recip();
                next[i] = (pos[i] as f32 + if sign[i] > 0 { 1. } else { 0. } - start[i]) / dir[i];
            }
        }
        let ok = |p: glam::IVec2| {
            p.min_element() >= 0
                && p.max_element() < self.n as i32
                && self.walkable[p.y as usize * self.n + p.x as usize]
        };
        while pos != last {
            let tx = if pos.x == last.x {
                f32::INFINITY
            } else {
                next.x
            };
            let tz = if pos.y == last.y {
                f32::INFINITY
            } else {
                next.y
            };
            if (tx - tz).abs() < 1e-6
                && (!ok(pos + glam::IVec2::new(sign.x, 0))
                    || !ok(pos + glam::IVec2::new(0, sign.y)))
            {
                return false;
            }
            let axis = usize::from(tz < tx);
            pos[axis] += sign[axis];
            next[axis] += step[axis];
            if !ok(pos) {
                return false;
            }
        }
        true
    }
    /// A* over edge portals followed by conservative line-of-sight pruning.
    pub fn path(&self, from: Vec2, to: Vec2, obstacles: &[Disc]) -> Option<Vec<Vec2>> {
        let start = self.cell(from)?;
        let goal = self.cell(to)?;
        if self.clear(from, to, obstacles) {
            return Some(vec![from, to]);
        }
        if !self.clear(from, self.center(start), obstacles)
            || !self.clear(self.center(goal), to, obstacles)
        {
            return None;
        }
        let mut prev = vec![usize::MAX; self.n * self.n];
        let mut cost = vec![usize::MAX; prev.len()];
        let heuristic =
            |i: usize| (i % self.n).abs_diff(goal % self.n) + (i / self.n).abs_diff(goal / self.n);
        let mut open = BinaryHeap::new();
        cost[start] = 0;
        open.push(Reverse((heuristic(start), 0, start)));
        while let Some(Reverse((_, g, i))) = open.pop() {
            if g != cost[i] {
                continue;
            }
            if i == goal {
                let mut way = vec![to];
                let mut k = i;
                loop {
                    way.push(self.center(k));
                    if k == start {
                        break;
                    }
                    k = prev[k];
                }
                way.push(from);
                way.reverse();
                let mut path = vec![from];
                let mut at = 0;
                while at + 1 < way.len() {
                    let mut end = at + 1;
                    while end + 1 < way.len() && self.clear(way[at], way[end + 1], obstacles) {
                        end += 1;
                    }
                    path.push(way[end]);
                    at = end;
                }
                return Some(path);
            }
            for j in [i.wrapping_sub(self.n), i + self.n, i.wrapping_sub(1), i + 1] {
                if j >= cost.len()
                    || !self.walkable[j]
                    || cost[j] <= g + 1
                    || (i % self.n).abs_diff(j % self.n) > 1
                {
                    continue;
                }
                if obstacles
                    .iter()
                    .any(|d| d.blocks(self.center(i), self.center(j), self.clearance))
                {
                    continue;
                }
                cost[j] = g + 1;
                prev[j] = i;
                open.push(Reverse((g + 1 + heuristic(j), g + 1, j)));
            }
        }
        None
    }
}
#[test]
fn slope_clearance_and_moving_obstacles_change_the_corridor() -> Result<()> {
    let mut t = Terrain::new(16, 16, 1)?;
    let (a, b) = (Vec2::new(-5.5, 0.5), Vec2::new(5.5, 0.5));
    let m = NavMesh::bake(Arc::new(t.clone()), Vec3::ZERO, 35., 0.2)?;
    assert_eq!(m.path(a, b, &[]), Some(vec![a, b]));
    let obstacle = [Disc {
        center: Vec2::ZERO,
        radius: 2.,
    }];
    let path = m.path(a, b, &obstacle).unwrap();
    assert!(path.len() > 2 && path.windows(2).all(|p| m.clear(p[0], p[1], &obstacle)));
    assert!(m.path(a, Vec2::ZERO, &obstacle).is_none());
    t.generate(|p| if p.x > 0. { 6. } else { 0. })?;
    let m = NavMesh::bake(Arc::new(t), Vec3::ZERO, 35., 0.2)?;
    assert!(m.path(a, b, &[]).is_none());
    assert!(m.path(Vec2::NAN, b, &[]).is_none());
    Ok(())
}

#[test]
fn translated_bake_samples_the_original_grid_without_roundoff() -> Result<()> {
    let t = Terrain::new(16, 31, 9)?;
    let m = NavMesh::bake(Arc::new(t), Vec3::new(11.37, 2., -9.06), 35., 0.)?;
    assert_eq!(
        m.patches().filter(|p| p.iter().all(|v| v.y == 2.)).count(),
        256
    );
    Ok(())
}
