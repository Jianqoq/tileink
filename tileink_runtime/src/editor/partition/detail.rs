//! A far scene is an authored HLOD for the whole cell. Keep it renderable
//! while the near scene decodes. Empty proxies stream only a texture tier.
use super::{Components, PreparedLayer, WorldCell};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use glam::Vec3;
use std::{
    path::{Path, PathBuf},
    thread::JoinHandle,
};

#[derive(Component, Reflect, Clone, Debug)]
#[reflect(Component)]
pub struct CellLod {
    /// Optional aggregate .tkscene in the same local coordinate system.
    pub scene: String,
    /// Maximum distance from the cell bounds, in metres.
    pub range: f32,
    /// Maximum resident dimension of a far material image.
    pub texture_limit: u32,
}
impl Default for CellLod {
    fn default() -> Self {
        Self {
            scene: String::new(),
            range: 512.,
            texture_limit: 256,
        }
    }
}
impl CellLod {
    pub(crate) fn valid(&self) -> bool {
        self.range.is_finite() && self.range > 0. && (1..=8192).contains(&self.texture_limit)
    }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Request {
    pub anchor: PathBuf,
    path: PathBuf,
    limit: Option<u32>,
}
impl Request {
    pub fn select(
        root: &Path,
        cell: &WorldCell,
        lod: Option<&CellLod>,
        delta: Vec3,
        current: Option<&Self>,
    ) -> Option<Self> {
        if cell.scene.is_empty() || !cell.valid() {
            return None;
        }
        let anchor = root.join(&cell.scene);
        let current = current.filter(|q| q.anchor == anchor);
        if cell.near(delta, current.is_some_and(|q| q.limit.is_none())) {
            return Some(Self {
                path: anchor.clone(),
                anchor,
                limit: None,
            });
        }
        let far = lod.filter(|q| q.valid())?;
        let d = (delta.abs() - Vec3::from(cell.half_size))
            .max(Vec3::ZERO)
            .length();
        if d > far.range + if current.is_some() { cell.margin } else { 0. } {
            return None;
        }
        let path = if far.scene.is_empty() {
            anchor.clone()
        } else {
            root.join(&far.scene)
        };
        Some(Self {
            anchor,
            path,
            limit: Some(far.texture_limit),
        })
    }
    pub fn start(
        &self,
        catalog: Components,
    ) -> std::io::Result<JoinHandle<anyhow::Result<PreparedLayer>>> {
        let path = self.path.clone();
        let Some(limit) = self.limit else {
            return PreparedLayer::start(path, catalog);
        };
        std::thread::Builder::new()
            .name("cell-proxy".into())
            .spawn(move || {
                let mut data = PreparedLayer::read(path, catalog)?;
                data.loaded.model.limit_textures(limit)?;
                Ok(data)
            })
    }
    // The same proxy may serve different near scenes. Texture-only tiers
    // preserve their own scene and are deliberately excluded.
    pub fn shares_proxy(&self, other: &Self) -> bool {
        self.limit.is_some()
            && self.path != self.anchor
            && other.path != other.anchor
            && self.path == other.path
            && self.limit == other.limit
    }
    pub fn texture_change(&self, next: &Self) -> bool {
        self.path == next.path && self.anchor == next.anchor && self.limit != next.limit
    }
}

#[test]
fn ranges_apply_hysteresis_to_both_tiers_and_reject_invalid_limits() {
    let cell = WorldCell {
        scene: "home.tkscene".into(),
        ..Default::default()
    };
    let mut far = CellLod {
        range: 64.,
        ..Default::default()
    };
    let pick =
        |x, current| Request::select(Path::new("scenes"), &cell, Some(&far), Vec3::X * x, current);
    let a = pick(22., None).unwrap();
    let b = pick(29., Some(&a)).unwrap();
    assert!(a.texture_change(&b));
    assert_eq!(pick(26., Some(&a)).as_ref(), Some(&a));
    assert_eq!(pick(26., Some(&b)).as_ref(), Some(&b));
    assert!(pick(83., Some(&b)).is_some());
    assert!(pick(85., Some(&b)).is_none());
    far.texture_limit = 0;
    assert!(!far.valid());
}
