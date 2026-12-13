use anyhow::Result;
use gfx_ui::message::MessageSender;
use gfx_ui::{
    elements::{CanvasScene, DynChildrenHandle},
    lib::peniko::kurbo::Rect,
    var::State,
};
use gfx_ui_shadcn::theme::Theme;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tileink::{PatternSampling, scene3d::DebugView};
use tileink_viewer::{
    asset::Model,
    studio::{Filter, Studio},
};

pub enum Message {
    Frame(u64, String),
    Loaded(u64, Box<Result<Model, String>>),
}

#[derive(Clone)]
pub struct Panel {
    pub sender: Rc<std::cell::OnceCell<MessageSender>>,
    pub generation: Rc<Cell<u64>>,
    pub samples: Rc<Cell<u8>>,
    pub request: Rc<Cell<u64>>,
    pub studio: Rc<RefCell<Studio>>,
    pub theme: Theme,
    pub scene: State<CanvasScene>,
    pub status: State<String>,
    pub file: State<String>,
    pub tree: DynChildrenHandle,
    pub inspector: DynChildrenHandle,
    pub page: Rc<Cell<usize>>,
    pub tab: Rc<Cell<usize>>,
    pub pan: Rc<Cell<bool>>,
}
impl Panel {
    pub fn receive(&self, msg: Message) -> Result<()> {
        match msg {
            Message::Frame(id, stats) if self.generation.get() == id => {
                self.status.set(stats);
                if self.samples.get() > 0 {
                    self.samples.set(self.samples.get() - 1);
                    self.publish();
                }
            }
            Message::Loaded(id, result) if self.request.get() == id => match *result {
                Ok(model) => {
                    *self.studio.borrow_mut() = Studio::new(model);
                    self.page.set(0);
                    self.tab.set(0);
                    self.rebuild()?;
                }
                Err(e) => self.status.set(format!("Could not open model · {e}")),
            },
            _ => {}
        }
        Ok(())
    }
    pub fn edit(&self, apply: impl FnOnce(&mut Studio)) {
        self.studio.borrow_mut().reset_history();
        self.navigate(apply);
    }
    pub fn navigate(&self, apply: impl FnOnce(&mut Studio)) {
        let mut state = self.studio.borrow_mut();
        apply(&mut state);
        self.samples.set(if state.settings.filter == Filter::Taa {
            7
        } else {
            0
        });
        drop(state);
        self.publish();
    }
    fn publish(&self) {
        let scale = self.studio.borrow().settings.scale;
        let studio = self.studio.clone();
        let tx = self.sender.clone();
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.scene.set(CanvasScene::new(move |canvas, m| {
            let size =
                [m.width, m.height].map(|d| (d * m.scale_factor * scale).round().max(1.) as u32);
            let studio = studio.clone();
            let tx = tx.clone();
            canvas.push_viewport(
                Rect::new(0., 0., m.width.into(), m.height.into()),
                size.into(),
                PatternSampling::Bilinear,
                move |ctx| {
                    let mut studio = studio.borrow_mut();
                    let image = studio.render(ctx, size)?;
                    // Deliver measurements after painting. No widget mutations
                    // or recursive rebuilds during Canvas recording.
                    if let Some(tx) = tx.get() {
                        let _ = tx.send(Message::Frame(generation, studio.stats.clone()));
                    }
                    Ok(image)
                },
            );
            Ok(())
        }));
    }
    pub fn toolbar(&self, bar: &DynChildrenHandle) -> Result<()> {
        self.button(bar, "Open…", true, |p| {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("3D models", &["gltf", "glb", "obj", "stl"])
                .add_filter("glTF 2.0", &["gltf", "glb"])
                .add_filter("Wavefront", &["obj"])
                .add_filter("Stereolithography", &["stl"])
                .pick_file()
            {
                let tx = p
                    .sender
                    .get()
                    .ok_or_else(|| anyhow::anyhow!("window not mounted"))?
                    .clone();
                let id = p.request.get() + 1;
                p.request.set(id);
                p.status.set("Loading model…".into());
                std::thread::Builder::new()
                    .name("model-import".into())
                    .spawn(move || {
                        let result = Model::load(path).map_err(|e| format!("{e:#}"));
                        let _ = tx.send(Message::Loaded(id, Box::new(result)));
                    })?;
            }
            Ok(())
        })?;
        self.button(bar, "Frame all", false, |p| {
            p.edit(|s| s.focus(false));
            Ok(())
        })?;
        self.button(bar, "Focus", false, |p| {
            p.edit(|s| s.focus(true));
            Ok(())
        })?;
        for (label, pan) in [("Orbit", false), ("Pan", true)] {
            self.button(bar, label, false, move |p| {
                p.pan.set(pan);
                p.status.set(format!("{label} mode"));
                Ok(())
            })?;
        }
        for (name, tab) in [("Material", 0), ("Transform", 1), ("Render", 2)] {
            self.button(bar, name, false, move |p| {
                p.tab.set(tab);
                p.inspect()
            })?;
        }
        Ok(())
    }
    pub fn rebuild(&self) -> Result<()> {
        let s = self.studio.borrow();
        self.file.set(s.model.name.clone());
        self.status
            .set(format!("{} primitives", s.model.primitives.len()));
        drop(s);
        self.edit(|_| {});
        self.nodes()?;
        self.inspect()
    }
    fn nodes(&self) -> Result<()> {
        let s = self.studio.borrow();
        let tree = &self.tree;
        tree.clear()?;
        let count = s.model.nodes.len();
        let unit = if count == 1 { "node" } else { "nodes" };
        self.caption(tree, State::new(format!("{count} {unit}")))?;
        let page = self.page.get();
        let visible = s.effective_visibility();
        for (i, n) in s.model.nodes.iter().enumerate().skip(page * 12).take(12) {
            let mut depth = 0;
            let mut parent = n.parent;
            while let Some(idx) = parent {
                depth += 1;
                parent = s.model.nodes[idx].parent;
            }
            let prefix = if visible[i] {
                if depth == 0 { "" } else { "↳ " }
            } else {
                "○ "
            };
            self.button(
                tree,
                format!(
                    "{}{}{}",
                    "  ".repeat(depth.min(4)),
                    prefix,
                    n.name.chars().take(22).collect::<String>()
                ),
                s.selected == i,
                move |p| {
                    p.studio.borrow_mut().selected = i;
                    p.nodes()?;
                    p.inspect()
                },
            )?;
        }
        if page > 0 {
            self.button(tree, "Previous", false, |p| {
                p.page.set(p.page.get() - 1);
                p.nodes()
            })?;
        }
        if (page + 1) * 12 < count {
            self.button(tree, "Next", false, |p| {
                p.page.set(p.page.get() + 1);
                p.nodes()
            })?;
        }
        self.button(
            tree,
            if s.visible[s.selected] {
                "Hide selected"
            } else {
                "Show selected"
            },
            true,
            |p| {
                p.edit(|s| s.visible[s.selected] ^= true);
                p.nodes()
            },
        )?;
        for warning in &s.model.warnings {
            self.caption(tree, State::new(warning.clone()))?;
        }
        Ok(())
    }
    fn inspect(&self) -> Result<()> {
        let s = self.studio.borrow();
        let side = &self.inspector;
        side.clear()?;
        let i = s.selected;
        let cfg = s.settings;
        match self.tab.get() {
            0 => {
                let Some(mid) = s.material() else {
                    return self.caption(
                        side,
                        State::new("Select a mesh to edit its material".to_owned()),
                    );
                };
                let mat = &s.model.materials[mid];
                let max_set = s
                    .model
                    .primitives
                    .iter()
                    .map(|p| p.colors.len())
                    .max()
                    .unwrap_or(0);
                if max_set > 0 {
                    self.button(
                        side,
                        format!("Vertex colors   COLOR_{}", s.color_set),
                        true,
                        move |p| {
                            p.edit(|s| s.color_set = (s.color_set + 1) % (max_set + 1));
                            p.inspect()
                        },
                    )?;
                }
                if !s.model.variants.is_empty() {
                    let label = s
                        .variant
                        .map_or("Default", |id| s.model.variants[id].as_str());
                    self.button(side, format!("Variant   {label}"), true, |p| {
                        p.edit(|s| {
                            s.variant = match s.variant {
                                None => Some(0),
                                Some(i) => (i + 1 < s.model.variants.len()).then_some(i + 1),
                            }
                        });
                        p.inspect()
                    })?;
                }
                self.caption(
                    side,
                    State::new(format!("Material   /   {}", s.model.material_names[mid])),
                )?;
                for (j, name) in ["Red", "Green", "Blue"].into_iter().enumerate() {
                    self.slider(name, mat.color[j], [0., 1.], move |s, v| {
                        s.model.materials[mid].color[j] = v
                    })?;
                }
                self.slider("Metallic", mat.metallic, [0., 1.], move |s, v| {
                    s.model.materials[mid].metallic = v
                })?;
                self.slider("Roughness", mat.roughness, [0., 1.], move |s, v| {
                    s.model.materials[mid].roughness = v
                })?;
            }
            1 => {
                self.caption(
                    side,
                    State::new(format!("Transform   /   {}", s.model.nodes[i].name)),
                )?;
                for (j, name) in ["Local X", "Local Y", "Local Z"].into_iter().enumerate() {
                    self.slider(
                        name,
                        s.offsets[i][j],
                        [-s.camera.radius, s.camera.radius],
                        move |s, v| s.offsets[i][j] = v,
                    )?;
                }
                self.slider(
                    "Rotation Y",
                    s.rotations[i],
                    [-std::f32::consts::PI, std::f32::consts::PI],
                    move |s, v| s.rotations[i] = v,
                )?;
                self.slider("Scale", s.scales[i], [0.1, 3.1], move |s, v| {
                    s.scales[i] = v
                })?;
                self.button(side, "Reset transform", true, move |p| {
                    p.navigate(|s| {
                        s.offsets[i] = glam::Vec3::ZERO;
                        s.rotations[i] = 0.;
                        s.scales[i] = 1.;
                    });
                    p.inspect()
                })?;
            }
            _ => {
                self.caption(side, State::new("Lighting and output".to_owned()))?;
                self.button(side, format!("AA   {}", cfg.filter.label()), true, |p| {
                    p.edit(Studio::next_filter);
                    p.inspect()
                })?;
                self.slider(
                    "Light direction",
                    cfg.direction,
                    [-std::f32::consts::PI, std::f32::consts::PI],
                    |s, v| s.settings.direction = v,
                )?;
                self.slider("Resolution", cfg.scale, [0.5, 1.5], |s, v| {
                    s.settings.scale = v
                })?;
                self.slider("Light intensity", cfg.intensity, [0., 12.], |s, v| {
                    s.settings.intensity = v
                })?;
                self.slider("Environment", cfg.environment, [0., 3.], |s, v| {
                    s.settings.environment = v
                })?;
                self.slider("Exposure", cfg.exposure, [0.01, 3.], |s, v| {
                    s.settings.exposure = v
                })?;
                self.slider("LOD error (px)", cfg.lod, [0., 20.], |s, v| {
                    s.settings.lod = v
                })?;
                self.button(
                    side,
                    if cfg.shadows {
                        "Shadows   On"
                    } else {
                        "Shadows   Off"
                    },
                    cfg.shadows,
                    |p| {
                        p.edit(|s| s.settings.shadows ^= true);
                        p.inspect()
                    },
                )?;
                self.slider("Contact radius", cfg.contact, [0., 0.25], |s, v| {
                    s.settings.contact = v
                })?;
                self.button(side, format!("View   {:?}", cfg.debug), true, |p| {
                    use DebugView::*;
                    p.edit(|s| {
                        s.settings.debug = match s.settings.debug {
                            Lit => Albedo,
                            Albedo => Normals,
                            Normals => Roughness,
                            Roughness => Metallic,
                            Metallic => Depth,
                            Depth => Lit,
                        }
                    });
                    p.inspect()
                })?;
            }
        }
        Ok(())
    }
}
