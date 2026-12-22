//! Adaptive maintenance for ordinary updateable BLASes. All changed geometry
//! is submitted on every update. Only *optional* rebuilds can be deferred.
mod budget;
mod quality;
use super::{QueryView, Result, invalid};
use crate::native::runtime::ray::{Build, MeshInput};
use crate::{
    NativeContext, NativeError, NativeShaderBatch, NativeShaderResource, NativeSubmission,
};
use budget::{Budget, Work};
use glam::Vec3;
use quality::{Quality, SAMPLES};
use std::{cell::RefCell, rc::Rc};

// Keep the probe cheaper than maintenance of a small mesh. Observe only
// referenced corners, since several LOD index sets can share one pose.
const MIN_TRIANGLES: u32 = SAMPLES as u32;
const INTERVAL: u64 = 8;
const MAX_PROBES: usize = 256;
const MAX_COST_RATIO: f64 = 1.35;

#[derive(Default)]
struct Group {
    slot: usize,
    width: usize,
    triangles: u32,
    generation: u64,
    age: u64,
    last: Option<u64>,
    reference: Option<Quality>,
    cost: Option<f64>,
    deferred: u64,
}

impl Group {
    fn dirty(&self, build: &Build) -> bool {
        build.meshes[self.slot..self.slot + self.width]
            .iter()
            .any(|m| m.refresh)
    }

    const fn due(&self) -> bool {
        match self.last {
            None => self.age == 0,
            Some(0) => self.age > 0,
            Some(last) => self.age - last >= INTERVAL,
        }
    }

    // Stratify across the whole index range. Vary the position inside
    // each stratum to avoid aliasing repeated vertex or triangle patterns.
    fn landmarks(&self, meshes: &[MeshInput], out: &mut Vec<[u32; 3]>) {
        let mut slot = self.slot;
        let mut base = 0;
        let corners = u64::from(self.triangles) * 3;
        for i in 0..SAMPLES {
            let x = (i as u32).wrapping_mul(0x9e37_79b9).wrapping_add(1 << 31);
            let offset = (((i as u64 * 65536 + u64::from(x >> 16)) * corners)
                / (SAMPLES as u64 * 65536)) as u32;
            while offset >= base + meshes[slot].indices {
                base += meshes[slot].indices;
                slot += 1;
            }
            out.push([
                3 * slot as u32,
                (offset - base) * 4,
                meshes[slot].vertex_stride(),
            ]);
        }
    }

    fn observe(&mut self, generation: u64, age: u64, points: &[Vec3]) {
        if generation != self.generation || self.last.is_some_and(|v| age <= v) {
            return;
        }
        self.last = Some(age);
        if age == 0 {
            self.reference = Quality::build(points);
            self.cost = self.reference.as_ref().map(|_| 1.);
        } else {
            self.cost = self.reference.as_ref().and_then(|q| q.ratio(points));
        }
    }

    fn changed(&mut self, refit: bool) {
        if refit {
            self.age += 1;
            if self.cost.is_some_and(|v| v > MAX_COST_RATIO) {
                self.deferred += 1;
            } else {
                self.deferred = 0;
            }
        } else {
            self.generation = self.generation.wrapping_add(1);
            self.age = 0;
            self.last = None;
            self.reference = None;
            self.cost = None;
            self.deferred = 0;
        }
    }
}

struct Probe {
    submission: NativeSubmission,
    targets: Vec<(usize, u64, u64)>,
    timing: Option<(Rc<crate::native::runtime::Timer>, Work)>,
}

#[derive(Default)]
pub(super) struct Maintenance {
    groups: Vec<Group>,
    pending: RefCell<Option<Probe>>,
    work: Work,
    budget: Budget,
}

impl Maintenance {
    pub(super) fn new(build: &Build, enabled: bool) -> Self {
        let mut result = Self::default();
        if !enabled {
            return result;
        }
        for (slot, m) in build.meshes.iter().enumerate() {
            let width = build.width(slot);
            if width == 0 || m.pose.as_ref().is_none_or(|p| p.cutout.is_some()) || m.clustered {
                continue;
            }
            let triangles = build.meshes[slot..slot + width]
                .iter()
                .map(|p| p.indices / 3)
                .sum();
            if triangles >= MIN_TRIANGLES {
                // A reused BLAS must be measured at an actual build first.
                let fresh = (m.previous.is_none() && m.cached.is_none())
                    || (build.meshes[slot..slot + width]
                        .iter()
                        .any(|part| part.refresh)
                        && !build.refit_mesh(slot));
                result.groups.push(Group {
                    slot,
                    width,
                    triangles,
                    age: u64::from(!fresh),
                    ..Default::default()
                });
            }
        }
        result
            .groups
            .sort_by_key(|g| std::cmp::Reverse(g.triangles));
        if !result.groups.is_empty() {
            result.work = Work::count(build);
        }
        result
    }

    pub(super) fn arm_timer(&self, map: &crate::native::runtime::ray::Acceleration) {
        if !self.groups.is_empty()
            && self.pending.borrow().is_none()
            && self.groups.iter().any(Group::due)
            && let Ok(timer) = map.adapter.timer()
        {
            let _ = map.native.maintenance.set(Rc::new(timer));
        }
    }

    fn poll(&mut self) -> Result<()> {
        let pending = self.pending.get_mut();
        if let Some(probe) = pending
            && probe.submission.is_complete()?
        {
            let data = probe.submission.readback()?;
            if let Some((timer, work)) = &probe.timing {
                let ns = timer
                    .elapsed()
                    .map_err(NativeError::Readback)?
                    .as_secs_f64()
                    * 1.0e9;
                self.budget.record(*work, ns);
            }
            let bytes = data
                .first()
                .filter(|v| v.len() == probe.targets.len() * SAMPLES * 12)
                .ok_or_else(|| invalid("invalid pose quality result"))?;
            let (rows, _) = bytes.as_chunks::<{ SAMPLES * 12 }>();
            for (&(i, generation, age), row) in probe.targets.iter().zip(rows) {
                let points =
                    bytemuck::pod_read_unaligned::<[[f32; 3]; SAMPLES]>(row).map(Vec3::from_array);
                self.groups[i].observe(generation, age, &points);
            }
            *pending = None;
        }
        Ok(())
    }

    pub(super) fn plan(&mut self, build: &mut Build, limit: u32) -> Result<()> {
        self.poll()?;
        let mut candidates = Vec::new();
        for group in &self.groups {
            if !group.dirty(build) {
                continue;
            }
            let pose = build.meshes[group.slot]
                .pose
                .as_mut()
                .ok_or_else(|| invalid("monitored pose missing from scene update"))?;
            if build.groups.is_none() {
                pose.refit_age = None;
            }
            if limit == 0 || group.last.is_none_or(|v| group.age - v > INTERVAL * 2) {
                continue;
            }
            if let Some(cost) = group.cost {
                pose.refit_age = Some(pose.refit_age.unwrap_or(1).max(1));
                if cost > MAX_COST_RATIO {
                    candidates.push((group, cost));
                }
            }
        }
        if candidates.is_empty() {
            return Ok(());
        }
        let Some(frame) = self.budget.frame(Work::count(build)) else {
            return Ok(());
        };
        schedule(&mut candidates, frame, |slot| {
            if let Some(pose) = &mut build.meshes[slot].pose {
                pose.refit_age = Some(0);
            }
        });
        Ok(())
    }

    pub(super) fn commit(&mut self, build: &Build) {
        for group in &mut self.groups {
            if group.dirty(build) {
                group.changed(build.refit_mesh(group.slot));
            }
        }
        if self.groups.iter().any(Group::due) {
            self.work = Work::count(build);
        }
    }
}

fn schedule(
    candidates: &mut [(&Group, f64)],
    mut frame: budget::Frame,
    mut rebuild: impl FnMut(usize),
) {
    candidates.sort_by(|(a, x), (b, y)| b.deferred.cmp(&a.deferred).then_with(|| y.total_cmp(x)));
    for &(g, _) in candidates.iter() {
        if frame.admit(g.triangles) {
            rebuild(g.slot);
        }
    }
}

impl QueryView {
    // Run after the current pose buffers have been made visible. An independent
    // receipt also works for clients that retire frames without reading them.
    pub(in crate::native::scene3d) fn probe_poses(&self, ctx: &NativeContext) -> Result<()> {
        let state = &self.maintenance;
        if state.groups.is_empty() || !self.map.built.get() || state.pending.borrow().is_some() {
            return Ok(());
        }
        let mut targets = Vec::new();
        let mut jobs = Vec::new();
        for (i, group) in state
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| g.due())
            .take(MAX_PROBES)
        {
            targets.push((i, group.generation, group.age));
            group.landmarks(&self.inputs, &mut jobs);
        }
        if !targets.is_empty() {
            let submission = self.sample_landmarks(ctx, &jobs)?;
            *state.pending.borrow_mut() = Some(Probe {
                submission,
                targets,
                timing: self
                    .map
                    .native
                    .maintenance
                    .get()
                    .map(|t| (Rc::clone(t), state.work)),
            });
        }
        Ok(())
    }

    fn sample_landmarks(&self, ctx: &NativeContext, jobs: &[[u32; 3]]) -> Result<NativeSubmission> {
        use super::super::gpu::program;
        use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};
        let meshes = self.descriptors().meshes;
        let source = format!(
            "#define TI_MESH_SLOTS {meshes}\n{}",
            include_str!("../../../../shaders/sampling/scene/pose_quality.hlsl")
        );
        let pipe = program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "pose_quality",
            [jobs.len() as u32 / 8, 8],
            &[R::Acceleration, R::Buffer, R::Buffer],
            vec![
                (30, "mesh_buffers", B::GeometryTable(meshes)),
                (0, "landmarks", B::ReadBuffer),
                (1, "positions", B::ReadWriteBuffer),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        let mut batch = NativeShaderBatch::new(ctx);
        let map = NativeShaderResource(batch.batch.acceleration(&self.map));
        let src = batch.buffer(bytemuck::cast_slice(jobs).to_vec())?;
        let dst = super::paths::scratch(&mut batch, std::mem::size_of_val(jobs))?;
        batch.record(&pipe, &[map, src, dst])?;
        batch
            .batch
            .readback(dst.0)
            .map_err(NativeError::Recording)?;
        batch.submit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_or_invalid_feedback_cannot_reuse_an_old_partition() {
        let points: [Vec3; SAMPLES] =
            std::array::from_fn(|i| Vec3::new((i % 8) as f32, (i / 8) as f32, 0.));
        let mut g = Group::default();
        assert!(g.due());
        g.observe(0, 0, &points);
        assert_eq!(g.cost, Some(1.));
        assert!(!g.due());
        g.changed(true);
        assert!(g.due());
        g.observe(0, 1, &points);
        g.observe(0, 0, &[Vec3::NAN; SAMPLES]);
        assert_eq!(g.cost, Some(1.));
        for _ in 0..INTERVAL {
            assert!(!g.due());
            g.changed(true);
        }
        assert!(g.due());
        g.changed(false);
        g.observe(0, INTERVAL + 1, &points);
        assert!(g.due() && g.reference.is_none());
        g.observe(1, 0, &[Vec3::ZERO; SAMPLES]);
        assert!(g.cost.is_none());
    }

    #[test]
    fn oversized_optional_build_cannot_borrow_a_future_frame() {
        let mut budget = Budget::default();
        budget.record(
            Work {
                build: 10000,
                refit: 0,
            },
            40000.,
        );
        budget.record(
            Work {
                build: 0,
                refit: 10000,
            },
            10000.,
        );
        let groups = [
            Group {
                slot: 0,
                triangles: 5000,
                ..Default::default()
            },
            Group {
                slot: 1,
                triangles: 900,
                deferred: 2,
                ..Default::default()
            },
            Group {
                slot: 2,
                triangles: 900,
                ..Default::default()
            },
        ];
        // Spare time covers one of the small groups. The older request
        // wins, and the oversized request cannot block it or go first.
        for _ in 0..10 {
            let plan = budget
                .frame(Work {
                    build: 0,
                    refit: 6800,
                })
                .unwrap();
            let mut slots = Vec::new();
            schedule(
                &mut [(&groups[0], 5.), (&groups[2], 3.), (&groups[1], 2.)],
                plan,
                |slot| slots.push(slot),
            );
            assert_eq!(slots, [1]);
        }
    }
}
