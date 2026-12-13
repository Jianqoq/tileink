//! Bind each placement to its own player and joint entities. The animation
//! plugin samples curves before transform propagation and Tileink extraction.
use crate::{asset::Model, editor::Scene};
use bevy_animation::{AnimatedBy, prelude::*};
use bevy_asset::{Assets, Handle};
use bevy_ecs::prelude::*;
use bevy_tileink::bevy_mesh::{
    morph::MorphWeights,
    skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
};
use std::collections::HashMap;
#[derive(Component)]
struct Playlist {
    rig: usize,
    nodes: Vec<(AnimationNodeIndex, f32)>,
    current: usize,
}
pub(crate) fn bind(scene: &mut Scene, model: &Model) {
    let actors: Vec<_> = (0..scene.len())
        .map(|i| (scene.placement(i), scene.object(i).source, scene.entity(i)))
        .collect();
    let (assets, _) = bind_set(scene.app.world_mut(), model, &actors, false);
    scene.app.insert_resource(assets);
}

pub(crate) fn bind_cell(
    world: &mut World,
    model: &Model,
    actors: &[(u32, usize, Entity)],
) -> Vec<Entity> {
    bind_set(world, model, actors, true).1
}

fn bind_set(
    world: &mut World,
    model: &Model,
    actors: &[(u32, usize, Entity)],
    streamed: bool,
) -> (BoundRigs, Vec<Entity>) {
    let mut players = Vec::new();
    let mut assets = BoundRigs::default();
    for (index, rig) in model.rigs.iter().enumerate() {
        let mut placements: std::collections::BTreeMap<u32, HashMap<usize, Entity>> =
            Default::default();
        for &(placement, source, id) in actors {
            if (rig.offset..rig.offset + rig.data.nodes).contains(&source) {
                placements
                    .entry(placement)
                    .or_default()
                    .insert(source - rig.offset, id);
            }
        }
        let mut clips = vec![];
        for clip in &rig.data.clips {
            clips.push(
                world
                    .resource_mut::<Assets<AnimationClip>>()
                    .add(clip.clone()),
            );
        }
        let (graph, ids) = AnimationGraph::from_clips(clips.iter().cloned());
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
        for placement in placements.values() {
            let get = |n: &usize| placement.get(n).copied();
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
                        rig: if streamed { usize::MAX } else { index },
                        nodes: nodes.clone(),
                        current: 0,
                    },
                ))
                .id();
            players.push(id);
            for n in placement.keys() {
                if let Some(e) = get(n) {
                    world
                        .entity_mut(e)
                        .insert((crate::asset::animation::target(*n), AnimatedBy(id)));
                }
            }
        }
        assets.0.push(Bound { clips, inverse });
    }
    (assets, players)
}
struct Bound {
    clips: Vec<Handle<AnimationClip>>,
    inverse: Vec<Handle<SkinnedMeshInverseBindposes>>,
}
#[derive(Resource, Default)]
struct BoundRigs(Vec<Bound>);

// Compare the animated fields, independent of channel order and interpolation.
// Removing a field without rebinding would freeze it at its last sampled value.
fn same_channels(a: &AnimationClip, b: &AnimationClip) -> bool {
    a.curves().len() == b.curves().len()
        && a.curves().iter().all(|(id, left)| {
            b.curves_for_target(*id).is_some_and(|right| {
                left.len() == right.len()
                    && left.iter().all(|c| {
                        right
                            .iter()
                            .any(|r| c.0.evaluator_id() == r.0.evaluator_id())
                    })
            })
        })
}

/// A reload can replace curve samples and inverse binds in place. A change to
/// joint ownership, target count or default weights needs a fresh game world.
pub(crate) fn compatible(a: &Model, b: &Model) -> bool {
    a.rigs.len() == b.rigs.len()
        && a.rigs.iter().zip(&b.rigs).all(|(x, y)| {
            let (s, t) = (&x.data, &y.data);
            x.offset == y.offset
                && s.nodes == t.nodes
                && s.weights == t.weights
                && s.clips.len() == t.clips.len()
                && s.clips
                    .iter()
                    .zip(&t.clips)
                    .all(|(a, b)| same_channels(a, b))
                && s.skins.len() == t.skins.len()
                && s.skins
                    .iter()
                    .zip(&t.skins)
                    .all(|(a, b)| a.node == b.node && a.joints == b.joints)
        })
}

pub(crate) fn refresh(world: &mut World, old: &Model, new: &Model) {
    if new.rigs.is_empty() || !compatible(old, new) {
        return;
    }
    world.resource_scope(|w, bindings: Mut<BoundRigs>| {
        for (i, (bound, rig)) in bindings.0.iter().zip(&new.rigs).enumerate() {
            if std::sync::Arc::ptr_eq(&rig.data, &old.rigs[i].data) {
                continue;
            }
            let mut clips = w.resource_mut::<Assets<AnimationClip>>();
            for (h, c) in bound.clips.iter().zip(&rig.data.clips) {
                if let Some(mut slot) = clips.get_mut(h) {
                    *slot = c.clone();
                }
            }
            let mut binds = w.resource_mut::<Assets<SkinnedMeshInverseBindposes>>();
            for (h, s) in bound.inverse.iter().zip(&rig.data.skins) {
                if let Some(mut slot) = binds.get_mut(h) {
                    *slot = SkinnedMeshInverseBindposes::from(s.inverse.clone());
                }
            }
            for mut list in w
                .query::<&mut Playlist>()
                .iter_mut(w)
                .filter(|l| l.rig == i)
            {
                for ((_, duration), clip) in list.nodes.iter_mut().zip(&rig.data.clips) {
                    *duration = clip.duration();
                }
            }
        }
    });
}

#[derive(bevy_ecs::schedule::ScheduleLabel, Debug, Hash, PartialEq, Eq, Clone)]
struct Scrub;

pub(crate) fn install_scrub(app: &mut bevy_app::App) {
    use bevy_transform::systems::{
        mark_dirty_trees, propagate_parent_transforms, sync_simple_transforms,
    };
    app.add_systems(
        Scrub,
        (
            bevy_animation::animate_targets,
            mark_dirty_trees,
            propagate_parent_transforms,
            sync_simple_transforms,
        )
            .chain(),
    );
}
/// Do not run arbitrary Update or PostUpdate systems while paused.
pub(crate) fn sample(world: &mut World) {
    world.run_schedule(Scrub);
    world.run_schedule(bevy_tileink::ExtractFrame);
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
