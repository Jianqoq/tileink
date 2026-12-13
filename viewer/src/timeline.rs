//! Local time and preview are transient. Each curve/edge edit goes through the
//! same validated reflected write and history as the rest of the Inspector.
mod ruler;
use crate::panel::Panel;
use anyhow::{Context, Result, ensure};
use bevy_ecs::entity::Entity;
use bevy_transform::components::Transform;
use gfx_ui::{
    elements::{DynChildren, DynChildrenHandle},
    layout::StyleExt,
    prelude::*,
};
use tileink_runtime::{
    studio::Studio,
    timeline::{self, Animator, Edge, Keyframe, Track},
};

#[derive(Default, Clone, Copy)]
pub(crate) struct Cursor {
    track: usize,
    time: f32,
    pub preview: Option<(Entity, Transform)>,
}

fn graph(s: &Studio) -> Result<&Animator> {
    s.scene
        .world()
        .get::<Animator>(s.scene.entity(s.selected))
        .context("select an Animator")
}
impl Panel {
    fn preview_key(&self, track: usize, time: f32) -> Result<()> {
        {
            let s = self.studio.borrow();
            let a = graph(&s)?;
            let strip = a.tracks.get(track).context("missing track")?;
            ensure!(
                (0.0..=strip.duration).contains(&time),
                "playhead outside track"
            );
            let preview = strip.sample(time).map(|p| (s.scene.entity(s.selected), p));
            self.timeline.set(Cursor {
                track,
                time,
                preview,
            });
        }
        self.publish();
        Ok(())
    }
    fn seek_key(&self, track: usize, time: f32) -> Result<()> {
        self.preview_key(track, time)?;
        self.inspect()
    }
    fn change_graph(&self, edit: impl FnOnce(&mut Animator)) -> Result<()> {
        let mut a = graph(&self.studio.borrow())?.clone();
        edit(&mut a);
        if let Err(e) = a.validate() {
            self.status.set(e.to_string());
            return self.inspect();
        }
        let pos = self.timeline.get();
        let i = pos.track.min(a.tracks.len() - 1);
        let t = pos.time.min(a.tracks[i].duration);
        self.studio
            .borrow_mut()
            .write_component(timeline::path(), Some(serde_json::to_value(a)?))?;
        self.update_title();
        self.seek_key(i, t)
    }
    pub(crate) fn action_row(
        &self,
        build: impl FnOnce(&Panel, &DynChildrenHandle) -> Result<()> + 'static,
    ) -> Result<()> {
        let p = self.clone();
        self.inspector.push_with::<DynChildren, _>(move |line, _| {
            line.flex_direction(flex_row())
                .align_items(align_center())
                .gap(px(4.))
                .height(px(29.))
                .flex_shrink(0.);
            build(&p, &line.handle())?;
            Ok(())
        })?;
        Ok(())
    }
    pub(crate) fn animation_fields(&self, s: &Studio) -> Result<()> {
        let a = graph(s)?;
        let pos = self.timeline.get();
        let i = pos.track.min(a.tracks.len() - 1);
        let track = &a.tracks[i];
        let time = pos.time.min(track.duration);
        let key = track.keys.iter().position(|k| k.time == time);
        self.group("Animation")?;
        self.field("Name".into(), track.name.clone(), move |p, v| {
            p.change_graph(|a| a.tracks[i].name = v.trim().to_owned())
        })?;
        self.field(
            "Length (s)".into(),
            track.duration.to_string(),
            move |p, v| {
                let d = v.trim().parse()?;
                p.change_graph(|a| a.tracks[i].duration = d)
            },
        )?;
        self.flag("Loop".into(), track.looping, move |p, v| {
            p.change_graph(|a| a.tracks[i].looping = v)
        })?;
        self.group("Timeline")?;
        self.ruler(i, track, time)?;
        self.field("Time (s)".into(), format!("{time:.3}"), move |p, v| {
            p.seek_key(i, v.trim().parse()?)
        })?;
        let scene_pose = s.scene.pose(s.selected);
        self.action_row(move |p, row| {
            p.button(
                row,
                if key.is_some() {
                    "Replace key"
                } else {
                    "Record key"
                },
                true,
                move |p| p.change_graph(|a| a.tracks[i].record(time, scene_pose)),
            )?;
            if let Some(k) = key {
                p.button(row, "Delete key", false, move |p| {
                    p.change_graph(|a| {
                        a.tracks[i].keys.remove(k);
                    })
                })?;
            }
            if pos.preview.is_some() {
                p.button(row, "Rest pose", false, |p| {
                    p.timeline.set(Cursor {
                        preview: None,
                        ..p.timeline.get()
                    });
                    p.publish();
                    p.inspect()
                })?;
            }
            Ok(())
        })?;
        if let Some(k) = key {
            self.pose_fields(track.keys[k].pose(), move |p, new| {
                p.change_graph(|a| a.tracks[i].keys[k] = Keyframe::capture(time, new))
            })?;
        }
        self.group("State graph")?;
        let count = a.tracks.len();
        self.action_row(move |p, row| {
            p.button(row, "Add state", true, move |p| {
                p.timeline.set(Cursor {
                    track: count,
                    ..Default::default()
                });
                p.change_graph(|a| {
                    let mut n = a.tracks.len() + 1;
                    while a.tracks.iter().any(|t| t.name == format!("State {n}")) {
                        n += 1;
                    }
                    a.tracks.push(Track::new(format!("State {n}")));
                })
            })?;
            if count > 1 {
                p.button(row, "Remove state", false, move |p| {
                    p.change_graph(|a| {
                        a.remove(i);
                    })
                })?;
            }
            Ok(())
        })?;
        // Make every node directly selectable, even without outgoing edges.
        for (id, t) in a.tracks.iter().enumerate() {
            let title = crate::library::shorten(&t.name, 15);
            let start = id == a.entry;
            self.action_row(move |p, row| {
                p.named_button(row, format!("State {id}"), title, id == i, move |p| {
                    p.seek_key(id, 0.)
                })?;
                if start {
                    p.caption(row, gfx_ui::var::State::new("Start".into()))?;
                } else {
                    p.named_button(
                        row,
                        format!("Start {id}"),
                        "Set start".into(),
                        false,
                        move |p| p.change_graph(|a| a.entry = id),
                    )?;
                }
                if id != i {
                    p.named_button(
                        row,
                        format!("Link to {id}"),
                        "Link here".into(),
                        false,
                        move |p| {
                            p.change_graph(|a| {
                                let mut trigger = String::new();
                                let mut n = 1;
                                while a.edges.iter().any(|e| e.from == i && e.trigger == trigger) {
                                    trigger = format!("event_{n}");
                                    n += 1;
                                }
                                a.edges.push(Edge {
                                    from: i,
                                    to: id,
                                    trigger,
                                    fade: 0.2_f32.min(a.tracks[id].duration),
                                });
                            })
                        },
                    )?;
                }
                Ok(())
            })?;
        }
        if !a.edges.is_empty() {
            self.group("Transitions")?;
            self.links(a, i)?;
        }
        self.remove_component(timeline::path())
    }
    fn links(&self, a: &Animator, current: usize) -> Result<()> {
        for (n, e) in a.edges.iter().enumerate() {
            let (from, to) = (e.from, e.to);
            let name = |i: usize| crate::library::shorten(&a.tracks[i].name, 12);
            let (left, right) = (name(from), name(to));
            self.action_row(move |p, row| {
                p.named_button(
                    row,
                    format!("Source {n}"),
                    left,
                    from == current,
                    move |p| p.seek_key(from, 0.),
                )?;
                p.caption(row, gfx_ui::var::State::new("→".to_string()))?;
                p.named_button(row, format!("Target {n}"), right, to == current, move |p| {
                    p.seek_key(to, 0.)
                })
            })?;
            if current != from {
                continue;
            }
            self.flag("At end".into(), e.trigger.is_empty(), move |p, on| {
                p.change_graph(|a| {
                    a.edges[n].trigger = if on {
                        String::new()
                    } else {
                        format!("event_{}", n + 1)
                    }
                })
            })?;
            if !e.trigger.is_empty() {
                self.field("Trigger".into(), e.trigger.clone(), move |p, s| {
                    p.change_graph(|a| a.edges[n].trigger = s.trim().to_owned())
                })?;
            }
            self.field("Fade (s)".into(), e.fade.to_string(), move |p, s| {
                let f = s.trim().parse()?;
                p.change_graph(|a| a.edges[n].fade = f)
            })?;
            self.named_button(
                &self.inspector,
                format!("Unlink {n}"),
                "Remove link".into(),
                false,
                move |p| {
                    p.change_graph(|a| {
                        a.edges.remove(n);
                    })
                },
            )?;
        }
        Ok(())
    }
}
