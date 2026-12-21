//! Bind-time hierarchy and compact, reversible residency for repeated plants.
//! One model can have several material packets and motion rigs. All use the
//! same local coordinates. Different source models must use distinct models.

use super::{Point, Rig, Wind, invalid, visit_points};
use glam::{Mat4, Vec3};
use rayon::prelude::*;
use tileink::{
    NativeContext, NativeError,
    scene3d::{
        Vertex,
        deform::{PoseLevel, PoseSource, PoseView, ResidentPose, simplify_pose},
    },
};
mod blades;
mod canopy;

/// One opaque or thin-diffuse triangle surface in bind order. A map entry
/// refers to an original point before UV and material splits.
pub struct Surface {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub map: Vec<u32>,
}

/// One source rig, in the same format as Rig::new. The bounds include
/// arbitrary phases and directions up to the supplied wind amplitudes.
pub struct Source {
    pub points: Vec<Point>,
    pub faces: Vec<[u32; 3]>,
    pub surfaces: Vec<Surface>,
    pub maximum: Wind,
}

struct Prepared {
    points: Vec<Point>,
    faces: Vec<[u32; 3]>,
    maps: Vec<Vec<u32>>,
    surfaces: Vec<PoseSource>,
    amplitudes: [f32; 2],
    auxiliary: bool,
}

/// A group of compact packets that share a GPU deformation job.
pub struct ResidentRig {
    pub rig: Rig,
    pub packets: Vec<ResidentPose>,
}

/// A plant template shared by placements with the same wind animation.
/// Retains the full CPU source for a close zoom or a film-quality render.
pub struct Model {
    context: NativeContext,
    bounds: [Vec3; 2],
    sources: Vec<Prepared>,
    resident: Vec<ResidentRig>,
}

pub(super) fn amplitudes(w: Wind) -> [f32; 2] {
    [w.strength * w.flex, w.strength * w.flutter]
}

impl Source {
    fn bounds(&self) -> Result<[Vec3; 2], NativeError> {
        if self.points.is_empty()
            || self.points.len() > 1 << 24
            || self.faces.is_empty()
            || self.faces.len() > (1 << 25) / 3
            || self.surfaces.is_empty()
            || [
                self.maximum.strength,
                self.maximum.flex,
                self.maximum.flutter,
            ]
            .iter()
            .any(|x| !(0.0..=3.0).contains(x))
        {
            return Err(invalid("invalid wind LOD source"));
        }
        let mut live = vec![false; self.points.len()];
        for &i in self.faces.as_flattened() {
            *live
                .get_mut(i as usize)
                .ok_or_else(|| invalid("invalid source triangle"))? = true;
        }
        for s in &self.surfaces {
            if s.vertices.len() != s.map.len()
                || s.map.len() > super::Stream::MAX_VERTICES
                || s.map
                    .iter()
                    .any(|&i| !live.get(i as usize).copied().unwrap_or(false))
            {
                return Err(invalid("invalid wind surface map"));
            }
        }
        let e = visit_points(&self.points, |_, _, _, _| {})?;
        Ok(e.bounds(self.maximum))
    }
}

// Bound the varying displacement over a local patch. The horizontal and
// height derivatives follow the sine terms of wind.hlsli. Blade pivots can
// lie beyond the patch. Include their arms and independent angular travel.
#[derive(Clone, Copy)]
struct Motion {
    stretch: f32,
    extra: f32,
}
impl Motion {
    fn measure(s: &Source) -> Self {
        let [bend, flutter] = amplitudes(s.maximum);
        let (mut height, mut arm, mut tail) = (0f32, 0f32, 0f32);
        for p in &s.points {
            height = height.max(p.position[2] - p.arm[2] - 0.18);
            arm = arm.max(Vec3::from(p.arm).length());
            tail = tail.max(p.pendant * 0.078);
        }
        let sway = height * height * 0.0024 + tail;
        let gust = height * 0.0038 + tail * 0.43;
        let along = sway * 0.31 + gust * 1.13;
        let across = 0.52 * sway * 0.39;
        let vertical = height * 0.0048;
        let delta = bend
            * (along * along
                + across * across
                + (vertical + 0.0038).powi(2)
                + (0.39 * vertical).powi(2))
            .sqrt();
        Self {
            stretch: 1. + delta,
            extra: 2. * arm * (delta + (0.341 * flutter).min(2.)) + 1.82 * bend * tail,
        }
    }
    // Bound how far a blade deviates from a single rigid rotation. Different
    // anchors on the same connected blade can be slightly different in f32.
    // Intervals that overlap in point order are conservatively treated as
    // connected. Unrelated rotation axes fall back to the full bound.
    fn local_slack(self, s: &Source) -> f32 {
        if self.extra == 0. || s.points.iter().any(|p| p.pendant != 0.) {
            return self.extra;
        }
        let mut ends = vec![0u32; s.points.len()];
        for &[a, b, c] in &s.faces {
            let k = a.min(b).min(c) as usize;
            ends[k] = ends[k].max(a.max(b).max(c));
        }
        let mut last = 0;
        let mut origin = Vec3::ZERO;
        let mut axis = None;
        let mut spread = 0f32;
        let mut reach = 0f32;
        for (i, (p, end)) in s.points.iter().zip(ends).enumerate() {
            let arm = Vec3::from(p.arm);
            let pivot = Vec3::from(p.position) - arm;
            if i == 0 || i > last {
                origin = pivot;
                axis = None;
            }
            last = last.max(end as usize);
            spread = spread.max(pivot.distance(origin));
            if arm != Vec3::ZERO {
                if axis.is_some_and(|old| old != p.axis) {
                    return self.extra;
                }
                axis = Some(p.axis);
                reach = reach.max(arm.length());
            }
        }
        // Derivative of the two phase terms in wind.hlsli with respect
        // to pivot position, and the operator norm of R - I.
        self.pivot_error(spread, reach, amplitudes(s.maximum)[1])
            .min(self.extra)
    }
    fn pivot_error(self, spread: f32, reach: f32, angle: f32) -> f32 {
        let slope = Vec3::new(4.8, -5.04, 3.1).length() * 0.24 * (1. + 0.74 * 0.42) * angle;
        2. * spread * (self.stretch - 1. + (0.341 * angle).min(2.) + slope * reach)
    }
}

// The prototype is assembled in two passes. The first pass measures the
// actual accumulated strip and mesh errors across all material packets.
// Subpixel cuts then share the same ceiling including that residual.
struct Hierarchy {
    surface: Surface,
    levels: Vec<PoseLevel>,
    original: usize,
}

impl Hierarchy {
    fn local(
        mut surface: Surface,
        points: &[Point],
        motion: Motion,
        slack: f32,
    ) -> Result<Self, NativeError> {
        for (v, &i) in surface.vertices.iter_mut().zip(&surface.map) {
            v.position = points[i as usize].position;
        }
        let mut levels = simplify_pose(&surface.vertices, &surface.indices, motion.stretch)?;
        for cut in &mut levels {
            cut.error += slack;
        }
        Ok(Self {
            original: surface.vertices.len(),
            surface,
            levels,
        })
    }
    fn finish(
        self,
        diameter: f32,
        motion: Motion,
        residual: f32,
    ) -> Result<(PoseSource, Vec<u32>), NativeError> {
        let Self {
            surface: s,
            mut levels,
            original,
        } = self;
        let coarsest = levels.last().map_or(&s.indices, |l| &l.indices);
        let mut count = coarsest.len();
        if count >= 12 {
            let limits = [1. / 32., 1. / 16., 1. / 8., 1. / 4., 1. / 2., 1.].map(|p| p * diameter);
            let cuts = canopy::cuts(&s.vertices, coarsest, &limits);
            for (indices, limit) in cuts.into_iter().zip(limits) {
                let error = limit * motion.stretch + motion.extra + residual;
                if indices.len() * 10 <= count * 9 && levels.last().is_none_or(|l| l.error < error)
                {
                    count = indices.len();
                    levels.push(PoseLevel { indices, error });
                }
            }
        }
        Ok((
            PoseSource::with_auxiliary_vertices(s.vertices, original, s.indices, levels)?,
            s.map,
        ))
    }
}

// GPU objects are thread-bound. Only independent source processing and
// topology work run on workers. Indexed iterators preserve packet order.
struct Local {
    input: Source,
    packets: Vec<Hierarchy>,
    bounds: [Vec3; 2],
    motion: Motion,
    auxiliary: bool,
}
impl Local {
    fn build(mut input: Source) -> Result<Self, String> {
        let mut bounds = input.bounds().map_err(|e| e.to_string())?;
        let mut motion = Motion::measure(&input);
        let slack = motion.local_slack(&input);
        let mut packets: Vec<_> = std::mem::take(&mut input.surfaces)
            .into_par_iter()
            .map(|p| Hierarchy::local(p, &input.points, motion, slack).map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        let before = input.points.len();
        blades::append(&mut input, &mut packets, motion);
        let auxiliary = input.points.len() != before;
        if auxiliary {
            bounds = visit_points(&input.points, |_, _, _, _| {})
                .map_err(|e| e.to_string())?
                .bounds(input.maximum);
            motion = Motion::measure(&input);
        }
        Ok(Self {
            input,
            packets,
            bounds,
            motion,
            auxiliary,
        })
    }
    fn finish(self, diameter: f32, motion: Motion, residual: f32) -> Result<Prepared, String> {
        let (surfaces, maps) = self
            .packets
            .into_par_iter()
            .map(|p| {
                p.finish(diameter, motion, residual)
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .unzip();
        let input = self.input;
        Ok(Prepared {
            points: input.points,
            faces: input.faces,
            maps,
            surfaces,
            amplitudes: amplitudes(input.maximum),
            auxiliary: self.auxiliary,
        })
    }
}

impl Model {
    /// Build the hierarchy from source meshes. No named species, artist LODs
    /// or camera paths are required. Alpha-masked, transmissive boundary,
    /// emissive or custom surfaces require full residency.
    /// # Errors
    /// Rejects malformed topology, motion limits and bind data.
    pub fn new(ctx: &NativeContext, inputs: Vec<Source>) -> Result<Self, NativeError> {
        if inputs.is_empty() {
            return Err(invalid("missing wind source"));
        }
        let mut bounds = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        let mut motion = Motion {
            stretch: 1.,
            extra: 0.,
        };
        let local = inputs
            .into_par_iter()
            .map(Local::build)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| invalid(&e))?;
        let mut residual = 0f32;
        for part in &local {
            let [min, max] = part.bounds;
            bounds = [bounds[0].min(min), bounds[1].max(max)];
            let m = part.motion;
            motion.stretch = motion.stretch.max(m.stretch);
            motion.extra = motion.extra.max(m.extra);
            for hierarchy in &part.packets {
                if let Some(l) = hierarchy.levels.last() {
                    residual = residual.max(l.error);
                }
            }
        }
        let diameter = (bounds[1] - bounds[0]).max_element();
        if !(diameter > 0. && diameter.is_finite()) {
            return Err(invalid("invalid plant extent"));
        }
        let sources = local
            .into_par_iter()
            .map(|p| p.finish(diameter, motion, residual))
            .collect::<Result<_, _>>()
            .map_err(|e| invalid(&e))?;
        Ok(Self {
            context: ctx.clone(),
            bounds,
            sources,
            resident: Vec::new(),
        })
    }

    /// Reuse a resident window until a view needs a finer cut. Supply
    /// every placement (including offscreen shadow casters). Pass a zero
    /// tolerance view to enable the exact original. Call before binding.
    /// # Errors
    /// Rejects an empty view or placement set and failed GPU allocations.
    pub fn prepare(
        &mut self,
        views: &[PoseView],
        models: &[Mat4],
    ) -> Result<&[ResidentRig], NativeError> {
        if views.is_empty() || models.is_empty() {
            return Err(invalid("empty plant placement or view list"));
        }
        let mut budget = f32::MAX;
        for &model in models {
            for view in views {
                budget = budget.min(view.allowance(model, self.bounds));
            }
            if budget == 0. {
                break;
            }
        }
        if self.resident.is_empty()
            || self
                .resident
                .iter()
                .flat_map(|r| &r.packets)
                .any(|p| !p.covers(budget))
        {
            // Replace only after every rig has bound successfully.
            self.resident = self
                .sources
                .iter()
                .map(|s| s.upload(&self.context, budget, self.bounds))
                .collect::<Result<_, _>>()?;
        }
        Ok(&self.resident)
    }

    /// Release residency when a plant leaves its streaming region.
    pub fn evict(&mut self) {
        self.resident.clear();
    }
}

impl Prepared {
    fn upload(
        &self,
        ctx: &NativeContext,
        budget: f32,
        bounds: [Vec3; 2],
    ) -> Result<ResidentRig, NativeError> {
        let packets = self
            .surfaces
            .iter()
            .map(|p| p.upload(ctx, budget))
            .collect::<Result<Vec<_>, _>>()?;
        let mut maps = packets
            .iter()
            .zip(&self.maps)
            .map(|(p, m)| {
                p.source_vertices()
                    .iter()
                    .map(|&i| m[i as usize])
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut rig = if !self.auxiliary && packets.iter().all(|p| p.minimum_error() == 0.) {
            Rig::new(
                ctx,
                &self.points,
                &self.faces,
                &maps.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            )?
        } else {
            let (points, faces) = self.compact(&mut maps);
            Rig::new(
                ctx,
                &points,
                &faces,
                &maps.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            )?
        };
        rig.limits = Some((bounds, self.amplitudes));
        Ok(ResidentRig { rig, packets })
    }

    fn compact(&self, maps: &mut [Vec<u32>]) -> (Vec<Point>, Vec<[u32; 3]>) {
        // Include all neighbours that contribute to an output normal, even
        // those across packet/UV boundaries. Preserve the original fan order.
        // A provider can append fitted vertices after all original packets.
        // Place each packet's surviving originals and derived points together
        // so a tile spanning the join still fits in shared memory. A point
        // shared across seams has one owner and one deformation result.
        let groups = if self.auxiliary { maps.len() } else { 1 };
        let mut remap = vec![u32::MAX; self.points.len()];
        for (p, map) in maps.iter().enumerate().rev() {
            let group = if self.auxiliary { p as u32 } else { 0 };
            for &i in map {
                remap[i as usize] = group;
            }
        }
        let active = remap.iter().map(|&i| i != u32::MAX).collect::<Vec<_>>();
        let mut faces = Vec::new();
        for &f in &self.faces {
            if let Some(&i) = f.iter().find(|&&i| active[i as usize]) {
                let group = remap[i as usize];
                for &j in &f {
                    if remap[j as usize] == u32::MAX {
                        remap[j as usize] = group;
                    }
                }
                faces.push(f);
            }
        }
        let mut offset = vec![0; groups];
        for &id in &remap {
            if id != u32::MAX {
                offset[id as usize] += 1;
            }
        }
        let mut count = 0;
        for start in &mut offset {
            let size = *start;
            *start = count;
            count += size;
        }
        let mut points = vec![Point::default(); count];
        for (i, id) in remap.iter_mut().enumerate() {
            if *id == u32::MAX {
                continue;
            }
            let cursor = &mut offset[*id as usize];
            points[*cursor] = self.points[i];
            *id = *cursor as u32;
            *cursor += 1;
        }
        for i in faces
            .as_flattened_mut()
            .iter_mut()
            .chain(maps.iter_mut().flatten())
        {
            *i = remap[*i as usize];
        }
        (points, faces)
    }
}

#[test]
fn compact_keeps_auxiliary_points_with_their_packet_and_preserves_fans() {
    // Two material packets, each with an original triangle, a fitted one
    // appended at the end, and one vertex on a shared material seam.
    let source = Prepared {
        points: (0..17)
            .map(|i| Point {
                position: [i as f32, 0., 0.],
                ..Point::default()
            })
            .collect(),
        faces: vec![
            [0, 1, 2],
            [3, 4, 5],
            [2, 3, 6],
            [6, 7, 8],
            [8, 9, 10],
            [11, 12, 13],
            [14, 15, 16],
        ],
        maps: vec![],
        surfaces: vec![],
        amplitudes: [0.; 2],
        auxiliary: true,
    };
    let mut maps = vec![vec![0, 1, 2, 11, 12, 13], vec![3, 4, 5, 2, 14, 15, 16]];
    let before = maps.clone();
    let (points, faces) = source.compact(&mut maps);
    let source_id = |i: u32| points[i as usize].position[0] as u32;
    assert_eq!(points.len(), 13);
    for (a, b) in maps.iter().zip(before) {
        assert_eq!(a.iter().copied().map(source_id).collect::<Vec<_>>(), b);
    }
    assert_eq!(maps[0][2], maps[1][3]);
    assert!(maps[0][5] < maps[1][0]);
    let restored = faces
        .into_iter()
        .map(|f| f.map(source_id))
        .collect::<Vec<_>>();
    assert_eq!(
        restored,
        [[0, 1, 2], [3, 4, 5], [2, 3, 6], [11, 12, 13], [14, 15, 16]]
    );
}
