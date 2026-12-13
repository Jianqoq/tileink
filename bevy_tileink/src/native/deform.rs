//! Extract only pose parameters. Bind vertices never change on the CPU.
use super::*;
use bevy_mesh::{
    morph::{MeshMorphWeights, MorphWeights},
    skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
};
use tileink::scene3d::deform::Pose;
#[derive(SystemParam)]
pub(super) struct Rigs<'w, 's> {
    skins: Query<'w, 's, &'static SkinnedMesh>,
    inverse: Res<'w, Assets<SkinnedMeshInverseBindposes>>,
    globals: Query<'w, 's, &'static GlobalTransform>,
    morph: Query<'w, 's, &'static MeshMorphWeights>,
    weights: Query<'w, 's, &'static MorphWeights>,
}
impl Rigs<'_, '_> {
    pub fn active(&self, e: Entity) -> bool {
        self.skins.contains(e) || self.morph.contains(e) || self.weights.contains(e)
    }
    pub fn pose(&self, e: Entity) -> Option<Pose> {
        let weights = match self.morph.get(e) {
            Ok(MeshMorphWeights::Value { weights }) => weights.clone(),
            Ok(MeshMorphWeights::Reference(e)) => self.weights.get(*e).ok()?.weights().to_vec(),
            Err(_) => self
                .weights
                .get(e)
                .map(|w| w.weights().to_vec())
                .unwrap_or_default(),
        };
        let mut pose = Pose {
            weights,
            ..Pose::default()
        };
        if let Ok(skin) = self.skins.get(e) {
            let bind = self.inverse.get(&skin.inverse_bindposes)?;
            if skin.joints.len() != bind.len() || bind.is_empty() {
                return None;
            }
            pose.inverse_mesh = self.globals.get(e).ok()?.to_matrix().inverse();
            if !pose.inverse_mesh.is_finite() || bind.iter().any(|m| !m.is_finite()) {
                return None;
            }
            pose.inverse_bind.extend_from_slice(bind);
            pose.joints.reserve(bind.len());
            for joint in &skin.joints {
                let world = self.globals.get(*joint).ok()?.to_matrix();
                if !world.is_finite() {
                    return None;
                }
                pose.joints.push(world);
            }
        }
        Some(pose)
    }
}
