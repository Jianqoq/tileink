//! Associate counters with the receipts that produced them. A driver memory
//! sample is process-wide, whereas logical attachment bytes belong to the view.
use super::*;

#[derive(Debug, Clone)]
pub struct PassProfile {
    pub label: &'static str,
    /// Offset from the start of CPU rendering, including any queue backpressure.
    pub offset: Duration,
    pub cpu: Duration,
    pub gpu: Option<Duration>,
    pub draws: usize,
    pub memory: tileink::PassResources,
    /// Zero-based indices of the last writers of imported resources.
    pub dependencies: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct FrameProfile {
    pub start: Instant,
    pub cpu: Duration,
    pub passes: Vec<PassProfile>,
    pub size: [u32; 2],
    pub scene: SceneStats,
    pub attachment_bytes: u64,
    pub meshes: usize,
    pub images: usize,
    pub materials: usize,
    pub instances: usize,
    pub poses: usize,
}
impl FrameProfile {
    pub fn draws(&self) -> usize {
        self.passes.iter().map(|p| p.draws).sum()
    }
    /// Timed queue work, excluding idle gaps. Never synthesize an interval
    /// for a backend or pass that does not supply timestamps.
    pub fn gpu(&self) -> Option<Duration> {
        self.passes.iter().map(|p| p.gpu).sum()
    }
}

#[derive(Default)]
pub(super) struct Pending {
    pub receipts: Vec<NativeSubmission>,
    pub frame: Option<FrameProfile>,
}
impl Pending {
    pub fn upload(receipts: Vec<NativeSubmission>) -> Self {
        Self {
            receipts,
            frame: None,
        }
    }
    pub fn complete(mut self) -> Result<Option<FrameProfile>> {
        let mut failure = None;
        let mut writers = std::collections::HashMap::new();
        for mut receipt in self.receipts {
            let memory = receipt.take_resources().unwrap_or_default();
            let info = receipt.pass_info();
            match receipt.wait_with_gpu_time() {
                Ok(gpu) => {
                    if let Some(frame) = &mut self.frame {
                        let (label, start, cpu, draws) =
                            info.unwrap_or(("Other", frame.start, Duration::ZERO, 0));
                        let dependencies = edges(
                            &mut writers,
                            &memory.reads,
                            &memory.writes,
                            frame.passes.len(),
                        );
                        frame.passes.push(PassProfile {
                            memory,
                            dependencies,
                            label,
                            offset: start.saturating_duration_since(frame.start),
                            cpu,
                            gpu,
                            draws,
                        });
                    }
                }
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(self.frame)
    }
}
/// Completed receipts can arrive several at a time. Retain one bounded
/// observation window per camera so readers can consume every completion.
#[derive(Default)]
pub(super) struct Completed(VecDeque<FrameProfile>);
impl Completed {
    pub(super) fn push(&mut self, frame: FrameProfile) {
        if self.0.len() == 120 {
            self.0.pop_front();
        }
        self.0.push_back(frame);
    }
    fn frames(&self) -> &VecDeque<FrameProfile> {
        &self.0
    }
}
impl Gpu {
    pub fn profiles(&self) -> &VecDeque<FrameProfile> {
        self.completed.frames()
    }
}

#[test]
fn every_retired_frame_reaches_the_profiler_in_queue_order() {
    let mut completed = Completed::default();
    for n in 0..125 {
        completed.push(FrameProfile {
            start: Instant::now(),
            cpu: Duration::ZERO,
            passes: vec![],
            size: [n, 1],
            scene: SceneStats::default(),
            attachment_bytes: 0,
            meshes: 0,
            images: 0,
            materials: 0,
            instances: 0,
            poses: 0,
        });
    }
    assert_eq!(
        completed
            .frames()
            .iter()
            .map(|f| f.size[0])
            .collect::<Vec<_>>(),
        (5..125).collect::<Vec<_>>()
    );
}

#[test]
fn disabled_timer_does_not_turn_missing_measurements_into_zero() {
    let mut f = FrameProfile {
        start: Instant::now(),
        cpu: Duration::ZERO,
        passes: Vec::new(),
        size: [1, 1],
        scene: SceneStats::default(),
        attachment_bytes: 0,
        meshes: 0,
        images: 0,
        materials: 0,
        instances: 0,
        poses: 0,
    };
    let pass = PassProfile {
        label: "Draw",
        offset: Duration::ZERO,
        cpu: Duration::ZERO,
        gpu: Some(Duration::from_micros(32)),
        draws: 3,
        memory: Default::default(),
        dependencies: vec![],
    };
    f.passes.push(pass.clone());
    assert_eq!(f.gpu(), pass.gpu);
    f.passes.push(PassProfile { gpu: None, ..pass });
    assert_eq!(f.draws(), 6);
    assert_eq!(f.gpu(), None);
}

// A later writer supersedes earlier versions. Deduplicate multiple inputs
// from the same producer, without inferring edges from human-readable labels.
fn edges<K: Copy + Eq + std::hash::Hash>(
    writers: &mut std::collections::HashMap<K, usize>,
    inputs: &[K],
    outputs: &[K],
    index: usize,
) -> Vec<usize> {
    let mut deps = inputs
        .iter()
        .filter_map(|id| writers.get(id).copied())
        .collect::<Vec<_>>();
    deps.sort_unstable();
    deps.dedup();
    for id in outputs {
        writers.insert(*id, index);
    }
    deps
}
#[test]
fn frame_edges_follow_latest_writer_and_ignore_external_inputs() {
    let mut writers = std::collections::HashMap::new();
    assert!(edges(&mut writers, &[1], &[2, 3], 0).is_empty());
    assert_eq!(edges(&mut writers, &[1, 2, 3], &[2], 1), [0]);
    assert_eq!(edges(&mut writers, &[2, 3], &[], 2), [0, 1]);
    assert_eq!(edges(&mut writers, &[2], &[], 3), [1]);
}
