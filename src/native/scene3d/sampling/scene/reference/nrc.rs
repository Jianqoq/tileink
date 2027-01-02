//! View-local RTXGI adapter. No SDK handles or shader headers are needed
//! by the normal path. Never truncate a path without a configured network.
use super::{NativeShaderBatch, NativeTexture, QueryView, SamplingDevice, resident};
use crate::{
    NativeError, NativeShaderResource,
    native::runtime::reconstruction::{Parameters, Pass, Session, nrc_extent},
};
use glam::Vec3;
use std::rc::{Rc, Weak};

#[derive(Default)]
pub(in crate::native::scene3d) struct State {
    network: Option<Network>,
    failed: bool,
}

pub(in crate::native::scene3d) struct Network {
    session: Rc<Session>,
    scene: Weak<()>,
    transform: Weak<()>,
    volume: [f32; 7],
    pub records: NativeTexture,
    pub output: NativeTexture,
}

pub(in crate::native::scene3d::sampling::scene) enum Preparation {
    Reused,
    Configured,
}

fn domain(scene: &QueryView) -> Option<[Vec3; 2]> {
    let mut low = Vec3::splat(f32::INFINITY);
    let mut high = -low;
    for key in &scene.keys {
        let mesh = scene.inputs.get(key.slot)?;
        let [a, b] = match &mesh.pose {
            Some(pose) => pose.bounds.get()?,
            None => mesh.local_bounds,
        };
        let m = key.model;
        let c = m.transform_point3((a + b) * 0.5);
        let d = (b - a) * 0.5;
        let e = m.x_axis.truncate().abs() * d.x
            + m.y_axis.truncate().abs() * d.y
            + m.z_axis.truncate().abs() * d.z;
        low = low.min(c - e);
        high = high.max(c + e);
    }
    Some([low, high])
}
fn contains(volume: [f32; 7], low: Vec3, high: Vec3) -> bool {
    (0..3).all(|i| low[i] >= volume[i] && high[i] <= volume[i + 3])
}

fn volume(
    low: Vec3,
    high: Vec3,
    streaming: bool,
    prior: Option<[f32; 7]>,
    reserve: Option<[Vec3; 2]>,
) -> Option<[f32; 7]> {
    let span = (high - low).max_element();
    if !low.is_finite()
        || !high.is_finite()
        || !span.is_normal()
        || span <= 0.
        || !low.cmple(high).all()
    {
        return None;
    }
    // Padding protects flat scenes and leaves room for moving instances.
    let margin = Vec3::splat(span / if streaming { 8. } else { 16. });
    let mut a = low - margin;
    let mut b = high + margin;
    let feature = if let Some(prior) = prior {
        // Streaming moves an active window through one coordinate system.
        // Expand only escaped axes, keeping the learned domain's detail scale.
        let old_low = Vec3::from_slice(&prior[..3]);
        let old_high = Vec3::from_slice(&prior[3..6]);
        let width = old_high - old_low;
        for i in 0..3 {
            a[i] = if low[i] < old_low[i] {
                a[i].min(old_low[i] - width[i])
            } else {
                old_low[i]
            };
            b[i] = if high[i] > old_high[i] {
                b[i].max(old_high[i] + width[i])
            } else {
                old_high[i]
            };
        }
        prior[6]
    } else {
        span / 4096.
    };
    if let Some([min, max]) = reserve {
        a = a.min(min);
        b = b.max(max);
    }
    (a.is_finite() && b.is_finite() && a.cmplt(b).all())
        .then_some([a.x, a.y, a.z, b.x, b.y, b.z, feature])
}
impl State {
    pub const fn current(&self) -> Option<&Network> {
        self.network.as_ref()
    }
    pub(in crate::native::scene3d::sampling::scene) fn prepare(
        &mut self,
        enabled: bool,
        device: &SamplingDevice,
        size: [u32; 2],
        scene: &QueryView,
        streaming: bool,
        reserve: Option<[Vec3; 2]>,
    ) -> Option<Preparation> {
        if !enabled {
            *self = Self::default();
            return None;
        }
        if self.failed {
            return None;
        }
        let identity = Rc::downgrade(&scene.identity);
        // The hybrid caller resets on a new coordinate generation. RTXGI
        // continuously retrains through scene edits and needs the scene to fit
        // its configured bounds, not an uninterrupted acceleration lineage.
        // See NVIDIA RTXGI NRC Guide, step 3 (see experiment report).
        let existing = self.network.as_mut().filter(|n| {
            n.output.size() == (size[0], size[1]) && (streaming || n.scene.ptr_eq(&identity))
        });
        // A pose revision can move geometry even when affine rows are stable.
        if existing.as_ref().is_some_and(|n| {
            n.scene.ptr_eq(&identity)
                && n.transform.ptr_eq(&scene.transform_revision)
                && scene.motion.is_none()
                && reserve.is_none_or(|[low, high]| contains(n.volume, low, high))
        }) {
            return Some(Preparation::Reused);
        }
        let bounds = domain(scene);
        let prior = if streaming {
            existing.as_ref().map(|n| n.volume)
        } else {
            None
        };
        if let Some(n) = existing
            && let Some([low, high]) = bounds
            && contains(n.volume, low, high)
            && reserve.is_none_or(|[low, high]| contains(n.volume, low, high))
        {
            n.scene = identity;
            n.transform = Weak::clone(&scene.transform_revision);
            return Some(Preparation::Reused);
        }
        self.network = None;
        self.network = (|| {
            let [low, high] = bounds?;
            let volume = volume(low, high, streaming, prior, reserve)?;
            let session = Session::nrc(&device.context, size, volume)?;
            Some(Network {
                session,
                scene: identity,
                volume,
                transform: Weak::clone(&scene.transform_revision),
                records: resident::texture(device, nrc_extent(size)).ok()?,
                output: resident::texture(device, size).ok()?,
            })
        })();
        self.failed = self.network.is_none();
        self.network.as_ref().map(|_| Preparation::Configured)
    }
}

impl Network {
    pub fn record(
        &self,
        b: &mut NativeShaderBatch,
        records: NativeShaderResource,
        color: NativeShaderResource,
        frame: u32,
    ) -> super::Result<NativeShaderResource> {
        let output = b.overwrite_texture(&self.output)?;
        b.batch
            .reconstruct(Pass {
                session: Rc::clone(&self.session),
                params: Parameters::Nrc(frame),
                images: Box::new([records.0, color.0, output.0]),
            })
            .map_err(NativeError::Recording)?;
        Ok(output)
    }
    pub fn end(&self) -> super::Result<()> {
        self.session.end_nrc().map_err(NativeError::Recording)
    }
    pub fn bytes(&self) -> u64 {
        [&self.records, &self.output]
            .iter()
            .map(|t| u64::from(t.size().0) * u64::from(t.size().1) * 16)
            .sum()
    }
}

#[test]
fn nrc_bounds_include_flat_and_translated_scenes() {
    let a = Vec3::new(110., -42., 9.);
    let b = a + Vec3::new(5., 1., 0.);
    let v = volume(a, b, false, None, None).unwrap();
    assert!((0..3).all(|i| v[i] < a[i] && v[i + 3] > b[i]));
    assert!(v[6] > 0.);
    assert!(volume(a, a, false, None, None).is_none());
    assert!(volume(b, a, false, None, None).is_none());
    assert!(volume(a, Vec3::splat(f32::INFINITY), false, None, None).is_none());
    assert_eq!(nrc_extent([13, 9]), [13, 29]);
}

#[cfg(test)]
#[test]
fn nrc_streaming_volume_holds_adjacent_windows_and_grows_without_losing_detail() {
    let low = Vec3::new(-96., -128., -96.);
    let high = Vec3::new(112., 15., 112.);
    let initial = volume(low, high, true, None, None).unwrap();
    let offset = Vec3::new(0., 0., -16.);
    assert!(contains(initial, low + offset, high + offset));
    let offset = 5. * offset;
    assert!(!contains(initial, low + offset, high + offset));
    let expanded = volume(low + offset, high + offset, true, Some(initial), None).unwrap();
    assert!(contains(expanded, low, high));
    assert!(contains(expanded, low + offset, high + offset));
    for index in [0, 1, 3, 4, 5, 6] {
        assert_eq!(initial[index], expanded[index]);
    }
    assert_eq!(volume(low, high, false, None, None).unwrap()[6], initial[6]);
}

#[test]
fn nrc_reserves_streamed_geometry_without_coarsening_features() {
    let low = Vec3::new(-96., 0., -96.);
    let high = Vec3::new(112., 52., 112.);
    let original = volume(low, high, true, None, None).unwrap();
    let reserve = [
        Vec3::new(-2048., -64., -2048.),
        Vec3::new(2048., 384., 2048.),
    ];
    let stable = volume(low, high, true, None, Some(reserve)).unwrap();
    let shifted = Vec3::new(-32., 0., 0.);
    assert!(!contains(original, low + shifted, high + shifted));
    assert!(contains(stable, low + shifted, high + shifted));
    assert!(contains(stable, reserve[0], reserve[1]));
    assert_eq!(stable[6], original[6]);
}
