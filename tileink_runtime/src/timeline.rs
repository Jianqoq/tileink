//! Authored local transform tracks. State and key data travel with the entity,
//! while the running clock and in-flight crossfade live only in the game.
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
}
impl Track {
    pub fn new(name: String) -> Self {
        Self {
            name,
            duration: 1.,
            looping: true,
            keys: Vec::new(),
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
    fn advance(&mut self, a: &Animator, dt: f32, pose: &mut Transform) {
        let rest = *self.rest.get_or_insert(*pose);
        let track = &a.tracks[self.state];
        let signal = self.pending.take();
        let end = self.seconds + dt >= track.duration;
        let outgoing = |s: &str| {
            a.edges
                .iter()
                .find(|e| e.from == self.state && e.trigger == s)
        };
        let requested = signal
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(outgoing);
        let automatic = if end { outgoing("") } else { None };
        if let Some(e) = requested.or(automatic) {
            let from = if requested.is_none() && self.fade.is_none() {
                track.sample(track.duration).unwrap_or(*pose)
            } else {
                *pose
            };
            self.seconds = if requested.is_some() {
                dt
            } else {
                self.seconds + dt - track.duration
            };
            self.state = e.to;
            // The clip clock loops. Fade time must be monotonic even when the
            // fade covers the entire clip or a tick crosses its endpoint.
            self.fade = (e.fade > 0.).then_some((from, e.fade, self.seconds));
        } else {
            self.seconds += dt;
            if let Some((_, _, elapsed)) = &mut self.fade {
                *elapsed += dt;
            }
        }
        let clip = &a.tracks[self.state];
        self.seconds = if clip.looping {
            self.seconds.rem_euclid(clip.duration)
        } else {
            self.seconds.min(clip.duration)
        };
        let target = clip.sample(self.seconds).unwrap_or(rest);
        *pose = if let Some((start, duration, elapsed)) = self.fade {
            let f = (elapsed / duration).min(1.);
            if f >= 1. {
                self.fade = None;
            }
            mix(start, target, f * f * (3. - 2. * f))
        } else {
            target
        };
    }
}
pub(crate) fn install(app: &mut App) {
    app.add_systems(
        FixedPostUpdate,
        tick.before(avian3d::prelude::PhysicsSystems::First),
    );
}
fn tick(time: Res<Time<Fixed>>, mut tracks: Query<(Ref<Animator>, &mut Player, &mut Transform)>) {
    for (a, mut player, mut pose) in &mut tracks {
        if a.is_changed() {
            player.valid = a.validate().is_ok();
            player.state = a.entry;
            player.fade = None;
            player.seconds = 0.;
        }
        if player.valid {
            player.advance(&a, time.delta_secs(), &mut pose);
        }
    }
}
