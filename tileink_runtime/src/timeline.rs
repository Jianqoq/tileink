//! Authored local transform tracks. State and key data travel with the entity,
//! while the running clock and in-flight crossfade live only in the game.
mod blend;
pub use blend::{AnimationEvent, Branch, Marker};
pub mod ik;
use anyhow::{Result, ensure};
use bevy_app::{App, FixedPostUpdate};
use bevy_ecs::prelude::*;
use bevy_reflect::{Reflect, TypePath};
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use glam::Quat;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
pub struct Keyframe {
    pub time: f32,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}
impl Keyframe {
    pub fn capture(time: f32, p: Transform) -> Self {
        Self {
            time,
            translation: p.translation.into(),
            rotation: p.rotation.to_array(),
            scale: p.scale.into(),
        }
    }
    pub fn pose(&self) -> Transform {
        Transform {
            translation: self.translation.into(),
            rotation: Quat::from_array(self.rotation),
            scale: self.scale.into(),
        }
    }
}
fn mix(a: Transform, b: Transform, t: f32) -> Transform {
    Transform {
        translation: a.translation.lerp(b.translation, t),
        rotation: a.rotation.slerp(b.rotation, t).normalize(),
        // Rest poses and interrupted fades can originate outside the track.
        // Preserve a non-singular transform when a mirrored axis must flip.
        scale: a.scale.abs().lerp(b.scale.abs(), t)
            * if t < 1. {
                a.scale.signum()
            } else {
                b.scale.signum()
            },
    }
}
#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub name: String,
    pub duration: f32,
    pub looping: bool,
    pub keys: Vec<Keyframe>,
    #[serde(default)]
    #[reflect(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    #[reflect(default)]
    pub blend: Vec<Branch>,
}
impl Track {
    pub fn new(name: String) -> Self {
        Self {
            name,
            duration: 1.,
            looping: true,
            keys: Vec::new(),
            markers: vec![],
            blend: vec![],
        }
    }
    /// Sorted insertion and exact replacement keep two edits at a timecode
    /// from creating an ambiguous zero-length segment.
    pub fn record(&mut self, time: f32, pose: Transform) {
        let key = Keyframe::capture(time, pose);
        let i = self.keys.partition_point(|k| k.time < time);
        if self.keys.get(i).is_some_and(|k| k.time == time) {
            self.keys[i] = key;
        } else {
            self.keys.insert(i, key);
        }
    }
    pub fn sample(&self, t: f32) -> Option<Transform> {
        let i = self.keys.partition_point(|k| k.time <= t);
        if i == 0 {
            return self.keys.first().map(Keyframe::pose);
        }
        let a = &self.keys[i - 1];
        let Some(b) = self.keys.get(i) else {
            return Some(a.pose());
        };
        Some(mix(a.pose(), b.pose(), (t - a.time) / (b.time - a.time)))
    }
}
#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// Empty means automatic at the end of this state. Named triggers are
    /// issued by game systems through Player::trigger.
    pub trigger: String,
    pub fade: f32,
}
#[derive(Clone, Debug, Reflect, Component, Serialize, Deserialize, PartialEq)]
#[reflect(Component)]
#[require(Player)]
pub struct Animator {
    pub tracks: Vec<Track>,
    pub edges: Vec<Edge>,
    pub entry: usize,
}
impl Default for Animator {
    fn default() -> Self {
        Self {
            tracks: vec![Track::new("Idle".into())],
            edges: vec![],
            entry: 0,
        }
    }
}
pub fn path() -> &'static str {
    Animator::type_path()
}
impl Animator {
    pub fn validate(&self) -> Result<()> {
        self.validate_tree()?;
        let mut names = std::collections::HashSet::new();
        ensure!(self.entry < self.tracks.len(), "missing initial state");
        for t in &self.tracks {
            ensure!(
                !t.name.trim().is_empty() && names.insert(t.name.trim()),
                "state names must be unique"
            );
            ensure!(
                (0.001..=86400.).contains(&t.duration),
                "duration must be between 1 ms and 24 hours"
            );
            let mut prev = -1.;
            for k in &t.keys {
                let p = k.pose();
                ensure!(
                    k.time > prev && (0.0..=t.duration).contains(&k.time),
                    "keys must be ordered within the track"
                );
                ensure!(
                    p.rotation.is_normalized()
                        && p.translation.is_finite()
                        && p.scale.is_finite()
                        && p.scale.abs().min_element() >= 1e-5,
                    "invalid key transform"
                );
                ensure!(
                    k.scale
                        .iter()
                        .zip(t.keys[0].scale)
                        .all(|(s, b)| s.signum() == b.signum()),
                    "scale cannot cross zero"
                );
                prev = k.time;
            }
        }
        let mut outgoing = std::collections::HashSet::new();
        for edge in &self.edges {
            ensure!(
                edge.from < self.tracks.len()
                    && edge.to < self.tracks.len()
                    && edge.from != edge.to,
                "invalid state link"
            );
            ensure!(
                (0.0..=self.tracks[edge.to].duration).contains(&edge.fade),
                "fade exceeds target duration"
            );
            if edge.fade > 0.
                && let (Some(a), Some(b)) = (
                    self.tracks[edge.from].keys.first(),
                    self.tracks[edge.to].keys.first(),
                )
            {
                ensure!(
                    a.scale
                        .iter()
                        .zip(b.scale)
                        .all(|(x, y)| x.signum() == y.signum()),
                    "mirrored states require a cut"
                );
            }
            ensure!(
                outgoing.insert((edge.from, edge.trigger.as_str())),
                "duplicate outgoing trigger"
            );
        }
        Ok(())
    }
    pub fn remove(&mut self, index: usize) -> bool {
        if self.tracks.len() <= 1 || index >= self.tracks.len() {
            return false;
        }
        self.tracks.remove(index);
        for track in &mut self.tracks {
            track.blend.retain(|b| b.track != index);
            for b in &mut track.blend {
                b.track -= usize::from(b.track > index);
            }
        }
        self.edges.retain(|e| e.from != index && e.to != index);
        for e in &mut self.edges {
            e.from -= usize::from(e.from > index);
            e.to -= usize::from(e.to > index);
        }
        self.entry = if self.entry == index {
            0
        } else {
            self.entry - usize::from(self.entry > index)
        };
        true
    }
}

/// Public control for gameplay. Transitions blend from the last displayed pose,
/// so interrupting an in-progress fade never jumps to a source clip endpoint.
#[derive(Component, Default)]
pub struct Player {
    state: usize,
    seconds: f32,
    pending: Option<String>,
    rest: Option<Transform>,
    fade: Option<(Transform, f32, f32)>,
    valid: bool,
    blend: f32,
    entered: bool,
}
impl Player {
    pub fn trigger(&mut self, signal: impl Into<String>) {
        self.pending = Some(signal.into());
    }
    pub fn state(&self) -> usize {
        self.state
    }
    pub fn time(&self) -> f32 {
        self.seconds
    }
    pub fn set_blend(&mut self, t: f32) {
        if t.is_finite() {
            self.blend = t.clamp(0., 1.);
        }
    }
    fn transition(&mut self, e: &Edge, from: Transform) {
        self.state = e.to;
        self.seconds = 0.;
        self.entered = false;
        self.fade = (e.fade > 0.).then_some((from, e.fade, 0.));
    }
    fn advance(
        &mut self,
        a: &Animator,
        mut dt: f32,
        pose: &mut Transform,
        mut emit: impl FnMut(usize, &Marker),
    ) {
        let rest = *self.rest.get_or_insert(*pose);
        if let Some(s) = self.pending.take()
            && !s.is_empty()
            && let Some(e) = a
                .edges
                .iter()
                .find(|e| e.from == self.state && e.trigger == s)
        {
            self.transition(e, *pose);
        }
        // Consume the exact portion of this fixed step in each state. Emit
        // (previous, next] and include zero only on entry and each wrap.
        loop {
            let t = &a.tracks[self.state];
            let end = dt >= t.duration - self.seconds;
            let passed = dt.min(t.duration - self.seconds);
            let next = if end {
                t.duration
            } else {
                self.seconds + passed
            };
            for m in &t.markers {
                if m.time <= next && (!self.entered || m.time > self.seconds) {
                    emit(self.state, m);
                }
            }
            self.entered = true;
            self.seconds = next;
            dt -= passed;
            let target = a.sample(self.state, next, self.blend, rest);
            *pose = if let Some((from, duration, elapsed)) = self.fade {
                let f = ((elapsed + passed) / duration).min(1.);
                self.fade = (f < 1.).then_some((from, duration, elapsed + passed));
                mix(from, target, f * f * (3. - 2. * f))
            } else {
                target
            };
            if !end {
                break;
            }
            if let Some(e) = a
                .edges
                .iter()
                .find(|e| e.from == self.state && e.trigger.is_empty())
            {
                self.transition(e, *pose);
            } else if t.looping {
                self.seconds = 0.;
                self.entered = false;
            } else {
                break;
            }
        }
    }
}
pub(crate) fn install(app: &mut App) {
    ik::install(app);
    app.add_message::<AnimationEvent>().add_systems(
        FixedPostUpdate,
        tick.before(avian3d::prelude::PhysicsSystems::First),
    );
}
fn tick(
    time: Res<Time<Fixed>>,
    mut events: MessageWriter<AnimationEvent>,
    mut tracks: Query<(Entity, Ref<Animator>, &mut Player, &mut Transform)>,
) {
    for (entity, a, mut player, mut pose) in &mut tracks {
        if a.is_changed() {
            player.valid = a.validate().is_ok();
            player.state = a.entry;
            player.fade = None;
            player.seconds = 0.;
            player.entered = false;
        }
        if player.valid {
            player.advance(&a, time.delta_secs(), &mut pose, |state, m| {
                events.write(AnimationEvent {
                    entity,
                    state,
                    name: m.name.clone(),
                    seconds: m.time,
                });
            });
        }
    }
}

#[test]
fn markers_cross_multiple_loops_and_exact_boundaries_once() {
    let mut a = Animator::default();
    a.tracks[0].duration = 0.125;
    a.tracks[0].markers = vec![
        Marker {
            time: 0.,
            name: "start".into(),
        },
        Marker {
            time: 0.125,
            name: "end".into(),
        },
    ];
    let mut p = Player::default();
    let mut marks = vec![];
    let mut pose = Transform::IDENTITY;
    for dt in [0.25, 0.01] {
        p.advance(&a, dt, &mut pose, |_, m| marks.push(m.name.clone()));
    }
    assert_eq!(marks, ["start", "end", "start", "end", "start"]);
    a.tracks[0].markers[1].time = 0.2;
    assert!(a.validate().is_err());
}
