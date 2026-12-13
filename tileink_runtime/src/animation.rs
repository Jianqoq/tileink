//! Bind each placement to its own player and joint entities. The animation
//! plugin samples curves before transform propagation and Tileink extraction.
use crate::{asset::Model, editor::Scene};
use bevy_animation::{AnimatedBy, prelude::*};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_tileink::bevy_mesh::{
    morph::MorphWeights,
    skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
};
use std::collections::HashMap;
#[derive(Component)]
struct Playlist {
    nodes: Vec<(AnimationNodeIndex, f32)>,
    current: usize,
}
pub(crate) fn bind(scene: &mut Scene, model: &Model) {
    for rig in &model.rigs {
        // Stable document IDs retain the placement order even after a tree move.
        let mut placements: HashMap<usize, Vec<(u32, Entity)>> = HashMap::new();
        for i in 0..scene.len() {
            let o = scene.object(i);
            if (rig.offset..rig.offset + rig.data.nodes).contains(&o.source) {
                placements
                    .entry(o.source - rig.offset)
                    .or_default()
                    .push((o.id, scene.entity(i)));
            }
        }
        for list in placements.values_mut() {
            list.sort_unstable()
        }
        let world = scene.app.world_mut();
        let mut clips = vec![];
        for clip in &rig.data.clips {
            clips.push(
                world
                    .resource_mut::<Assets<AnimationClip>>()
                    .add(clip.clone()),
            );
        }
        let (graph, ids) = AnimationGraph::from_clips(clips);
        let graph = world.resource_mut::<Assets<AnimationGraph>>().add(graph);
        let nodes: Vec<_> = ids
            .into_iter()
            .zip(&rig.data.clips)
            .map(|(id, c)| (id, c.duration()))
            .collect();
        let mut binds = world.resource_mut::<Assets<SkinnedMeshInverseBindposes>>();
        let inverse = rig
            .data
            .skins
            .iter()
            .map(|s| binds.add(SkinnedMeshInverseBindposes::from(s.inverse.clone())))
            .collect::<Vec<_>>();
        for i in 0..placements.values().map(Vec::len).max().unwrap_or(0) {
            let get = |n: &usize| placements.get(n)?.get(i).map(|v| v.1);
            for (skin, h) in rig.data.skins.iter().zip(&inverse) {
                if let Some(e) = get(&skin.node)
                    && let Some(joints) = skin.joints.iter().map(get).collect::<Option<Vec<_>>>()
                {
                    world.entity_mut(e).insert(SkinnedMesh {
                        joints,
                        inverse_bindposes: h.clone(),
                    });
                }
            }
            for (n, w) in &rig.data.weights {
                if let Some(e) = get(n)
                    && let Ok(weights) = MorphWeights::new(w.clone(), None)
                {
                    world.entity_mut(e).insert(weights);
                }
            }
            if nodes.is_empty() {
                continue;
            }
            let mut player = AnimationPlayer::default();
            player.play(nodes[0].0).repeat();
            let id = world
                .spawn((
                    player,
                    AnimationGraphHandle(graph.clone()),
                    Playlist {
                        nodes: nodes.clone(),
                        current: 0,
                    },
                ))
                .id();
            for n in placements.keys() {
                if let Some(e) = get(n) {
                    world
                        .entity_mut(e)
                        .insert((crate::asset::animation::target(*n), AnimatedBy(id)));
                }
            }
        }
    }
}
pub(crate) fn seek(world: &mut World, next: bool, delta: f32) -> bool {
    let mut changed = false;
    for (mut player, mut list) in world
        .query::<(&mut AnimationPlayer, &mut Playlist)>()
        .iter_mut(world)
    {
        if next {
            list.current = (list.current + 1) % list.nodes.len();
            player.stop_all();
        }
        let (node, duration) = list.nodes[list.current];
        let clip = player.play(node).repeat();
        let t = if next {
            0.
        } else {
            (clip.seek_time() + delta).rem_euclid(duration)
        };
        clip.set_seek_time(t);
        changed = true;
    }
    changed
}
