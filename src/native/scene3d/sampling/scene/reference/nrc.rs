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
pub(in crate::native::scene3d::sampling::scene) struct State {
    network: Option<Network>,
    failed: bool,
}

pub(in crate::native::scene3d::sampling::scene) struct Network {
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
fn volume(low: Vec3, high: Vec3) -> Option<[f32; 7]> {
    let span = (high - low).max_element();
    if !span.is_normal() || span <= 0. || !low.cmple(high).all() {
        return None;
    }
    // Padding protects flat scenes and leaves room for moving instances.
    let margin = Vec3::splat(span / 16.);
    let a = low - margin;
    let b = high + margin;
    (a.is_finite() && b.is_finite() && a.cmplt(b).all()).then_some([
        a.x,
        a.y,
        a.z,
        b.x,
        b.y,
        b.z,
        span / 4096.,
    ])
}
impl State {
    pub const fn current(&self) -> Option<&Network> {
        self.network.as_ref()
    }
    pub fn prepare(
        &mut self,
        enabled: bool,
        device: &SamplingDevice,
        size: [u32; 2],
        scene: &QueryView,
        reuse_geometry_parent: bool,
    ) -> Option<Preparation> {
        if !enabled {
            *self = Self::default();
            return None;
        }
        if self.failed {
            return None;
        }
        let identity = Rc::downgrade(&scene.identity);
        let parent = reuse_geometry_parent
            .then_some(scene.geometry_parent.as_ref())
            .flatten();
        let existing = self.network.as_mut().filter(|n| {
            n.output.size() == (size[0], size[1])
                && (n.scene.ptr_eq(&identity)
                    || parent.is_some_and(|previous| n.scene.ptr_eq(previous)))
        });
        // A pose revision can move geometry even when affine rows are stable.
        if existing.as_ref().is_some_and(|n| {
            n.scene.ptr_eq(&identity)
                && n.transform.ptr_eq(&scene.transform_revision)
                && scene.motion.is_none()
        }) {
            return Some(Preparation::Reused);
        }
        let bounds = domain(scene);
        if let Some(n) = existing
            && let Some([low, high]) = bounds
            && (0..3).all(|i| low[i] >= n.volume[i] && high[i] <= n.volume[i + 3])
        {
            n.scene = identity;
            n.transform = Weak::clone(&scene.transform_revision);
            return Some(Preparation::Reused);
        }
        self.network = None;
        self.network = (|| {
            let [low, high] = bounds?;
            let volume = volume(low, high)?;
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
    let v = volume(a, b).unwrap();
    assert!((0..3).all(|i| v[i] < a[i] && v[i + 3] > b[i]));
    assert!(v[6] > 0.);
    assert!(volume(a, a).is_none());
    assert!(volume(b, a).is_none());
    assert!(volume(a, Vec3::splat(f32::INFINITY)).is_none());
    assert_eq!(nrc_extent([13, 9]), [13, 29]);
}
