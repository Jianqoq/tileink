//! One output per visible primitive and motion identity. Both viewports sample
//! it, but keep independent TAA history and submission retirement.
use super::*;
use bevy_mesh::{Mesh as BevyMesh, VertexAttributeValues as V};
use std::{collections::HashMap, rc::Weak};
use tileink::scene3d::deform::{Deformer, Influence, MorphDelta, Pose, Stream};

/// Freeze the same vertex streams as a live draw for a one-shot bake.
/// A GPU readback is needed only for posed meshes because the CPU builds
/// the immutable triangle hierarchy before GPU traversal.
pub fn snapshot_mesh(
    ctx: &NativeContext,
    p: &Primitive,
    pose: Option<&Pose>,
    set: usize,
    shaded: bool,
) -> Result<pbr::trace::Mesh> {
    let mut vertices = std::borrow::Cow::Borrowed(p.vertices.as_slice());
    let mut attrs = std::borrow::Cow::Borrowed(p.attributes.as_slice());
    if let Some(colors) = set.checked_sub(1).and_then(|i| p.colors.get(i)) {
        for (a, &c) in attrs.to_mut().iter_mut().zip(colors) {
            a.color = c;
        }
    }
    if let Some(pose) = pose
        && let Some(deformer) = upload(ctx, p, &attrs)?
    {
        let stream = deformer.stream()?;
        deformer.evaluate(pose, &stream)?.wait()?;
        stream.snapshot(vertices.to_mut(), attrs.to_mut())?;
    }
    if shaded {
        pbr::trace::Mesh::build_with_attributes(&vertices, &p.indices, &attrs)
    } else {
        pbr::trace::Mesh::build(&vertices, &p.indices)
    }
}

pub(super) fn upload(
    ctx: &NativeContext,
    p: &Primitive,
    attrs: &[pbr::Attributes],
) -> Result<Option<Deformer>> {
    let Some(mesh) = &p.bind else { return Ok(None) };
    let skin = match (
        mesh.attribute(BevyMesh::ATTRIBUTE_JOINT_INDEX),
        mesh.attribute(BevyMesh::ATTRIBUTE_JOINT_WEIGHT),
    ) {
        (None, None) => vec![],
        (Some(V::Uint16x4(j)), Some(V::Float32x4(w))) if j.len() == w.len() => j
            .iter()
            .zip(w)
            .map(|(&joints, &weights)| Influence { joints, weights })
            .collect(),
        _ => return Err(NativeError::Recording("invalid joint streams".into())),
    };
    let targets = mesh
        .morph_targets()
        .into_iter()
        .flatten()
        .map(|m| MorphDelta {
            position: m.position.to_array(),
            normal: m.normal.to_array(),
            tangent: m.tangent.to_array(),
        })
        .collect::<Vec<_>>();
    let (deformer, upload) = Deformer::upload(ctx, &p.vertices, attrs, &skin, &targets)?;
    upload.wait()?;
    Ok(Some(deformer))
}

#[test]
fn rejected_pose_preserves_the_last_published_stream()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use bevy_mesh::{
        Mesh3d,
        morph::{MorphAttributes, MorphWeights},
    };
    let mut app = bevy_app::App::new();
    app.add_plugins(crate::TileinkPlugin);
    let mut mesh = BevyMesh::from(bevy_shape::Cuboid::default());
    mesh.set_morph_targets(vec![
        MorphAttributes::new(Vec3::X, Vec3::ZERO, Vec3::ZERO);
        mesh.count_vertices()
    ]);
    let h = app
        .world_mut()
        .resource_mut::<bevy_asset::Assets<BevyMesh>>()
        .add(mesh);
    app.world_mut()
        .spawn((Mesh3d(h), MorphWeights::new(vec![0.5], None)?));
    app.update();
    let mut frame = app.world_mut().remove_resource::<RenderFrame>().unwrap();
    let mut model = frame.native_model.take().unwrap();
    let ctx = NativeContext::new(
        if cfg!(feature = "dx12") {
            tileink::NativeBackend::Dx12
        } else if cfg!(feature = "vulkan") {
            tileink::NativeBackend::Vulkan
        } else {
            tileink::NativeBackend::Metal
        },
        &tileink::NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: cfg!(feature = "vulkan")
                && std::env::var_os("TILEINK_TEST_VALIDATION").is_some(),
        },
    )?;
    // A static thumbnail using the same assets must not evict the main pose.
    let main = super::Gpu::new(&ctx, &model)?;
    let mut icon = main.fork_view();
    icon.sync_view(&main);
    let mut work = Vec::new();
    main.streams.borrow_mut().prepare(
        &frame,
        &model,
        &main.meshes,
        &main.residency,
        &mut work,
        None,
    )?;
    let key = u64::from(frame.instances[0].motion_key) << 32;
    icon.streams.borrow_mut().prepare(
        &RenderFrame::default(),
        &model,
        &icon.meshes,
        &icon.residency,
        &mut work,
        None,
    )?;
    for receipt in work {
        receipt.wait()?;
    }
    assert!(main.streams.borrow().get(key).is_some());
    let meshes = [Rc::new(Geometry::new(&ctx, &model.primitives[0], 0)?)];
    let mut streams = Streams::default();
    let mut work = Vec::new();
    let key = frame.instances[0].motion_key;
    let id = u64::from(key) << 32;
    streams.prepare(
        &frame,
        &model,
        &meshes,
        &Residency::default(),
        &mut work,
        None,
    )?;
    let prior = streams.get(id).unwrap().clone();
    model.materials[0].ray_visible = false;
    streams.refit(
        &model,
        &meshes,
        &frame,
        &Residency::default(),
        None,
        &mut work,
    )?;
    assert!(streams.posed(id).is_none());
    model.materials[0].ray_visible = true;
    model.materials[0].transmission = 1.;
    streams.refit(
        &model,
        &meshes,
        &frame,
        &Residency::default(),
        None,
        &mut work,
    )?;
    assert!(streams.posed(id).is_none());
    model.materials[0].transmission = 0.;
    streams.refit(
        &model,
        &meshes,
        &frame,
        &Residency::default(),
        None,
        &mut work,
    )?;
    let ray = streams.posed(id).unwrap();
    let mat = pbr::Material::default();
    let bounds = pbr::trace::Scene::new(vec![ray.instance(Mat4::IDENTITY, &mat).unwrap()])
        .bounds()
        .unwrap();
    assert!((bounds.1.x - 1.).abs() < 0.0001);
    streams.refit(
        &model,
        &meshes,
        &frame,
        &Residency::default(),
        None,
        &mut work,
    )?;
    assert!(std::ptr::eq(ray, streams.posed(id).unwrap()));
    frame.poses.get_mut(&key).unwrap().weights[0] = f32::NAN;
    assert!(
        streams
            .prepare(
                &frame,
                &model,
                &meshes,
                &Residency::default(),
                &mut work,
                None
            )
            .is_err()
    );
    frame.poses.get_mut(&key).unwrap().weights[0] = 0.5;
    streams.prepare(
        &frame,
        &model,
        &meshes,
        &Residency::default(),
        &mut work,
        None,
    )?;
    for receipt in work {
        receipt.wait()?;
    }
    assert!(Rc::ptr_eq(&prior, streams.get(id).unwrap()));
    Ok(())
}
/// Animation LOD is opt-in with geometric LOD. A renderer may revisit the same
/// extraction from multiple cameras. A close view can always request full rate.
pub(super) struct Sampling<'a> {
    pub view: tileink::scene3d::View,
    pub height: u32,
    pub bounds: &'a [Option<update::Extent>],
}
impl Sampling<'_> {
    fn interval(&self, instance: &crate::Instance, pose: &Pose) -> u64 {
        let Some(Some(b)) = self.bounds.get(instance.source) else {
            return 1;
        };
        let (center, half) = b.posed(Some(pose), instance.world);
        let distance = -self.view.camera.transform_point3(center).z;
        let radius = half.length();
        if distance <= radius + self.view.near || radius <= 0. {
            return 1;
        }
        let px = radius * self.height as f32
            / ((distance - radius) * (self.view.vertical_fov * 0.5).tan());
        if px < 12. {
            4
        } else if px < 48. {
            2
        } else {
            1
        }
    }
}
struct Update<'a> {
    key: u64,
    geo: &'a Rc<Geometry>,
    deformer: &'a Deformer,
    pose: &'a Pose,
    stream: Rc<Stream>,
}
struct Live {
    revision: u64,
    geometry: Weak<Geometry>,
    pose: Pose,
    stream: Rc<Stream>,
    pool: Vec<Rc<Stream>>,
    seen: bool,
    ray_mesh: std::cell::OnceCell<pbr::trace::GpuPose>,
}
#[derive(Default)]
pub(super) struct Streams(HashMap<u64, Live>);
impl Streams {
    pub fn prepare(
        &mut self,
        frame: &RenderFrame,
        model: &Model,
        meshes: &[Rc<Geometry>],
        pages: &Residency,
        pending: &mut Vec<NativeSubmission>,
        sampling: Option<Sampling<'_>>,
    ) -> Result<()> {
        for live in self.0.values_mut() {
            live.seen = false
        }
        let mut changes = Vec::new();
        for obj in frame.instances.iter().filter(|o| o.visible) {
            let Some(pose) = frame.poses.get(&obj.motion_key) else {
                continue;
            };
            let src = pages.source(obj.segment, model, meshes)?;
            let Some(node) = src.model.nodes.get(obj.source) else {
                continue;
            };
            let interval = sampling.as_ref().map_or(1, |s| {
                Sampling {
                    view: s.view,
                    height: s.height,
                    bounds: pages.bounds(obj.segment, s.bounds),
                }
                .interval(obj, pose)
            });
            for j in node.primitives.clone() {
                let geo = &src.meshes[j];
                let Some(deformer) = &geo.deformer else {
                    continue;
                };
                let id = (u64::from(obj.motion_key) << 32) | j as u64;
                let stream = if let Some(live) = self.0.get_mut(&id)
                    && live.geometry.as_ptr() == Rc::as_ptr(geo)
                {
                    live.seen = true;
                    let elapsed = frame.revision.wrapping_sub(live.revision);
                    if &live.pose == pose
                        || ((1..interval).contains(&elapsed)
                            && live.pose.inverse_bind == pose.inverse_bind)
                    {
                        continue;
                    }
                    if Rc::strong_count(&live.stream) == 1 {
                        live.stream.clone()
                    } else if let Some(i) = live.pool.iter().position(|s| Rc::strong_count(s) == 1)
                    {
                        live.pool.swap_remove(i)
                    } else {
                        Rc::new(deformer.stream()?)
                    }
                } else {
                    Rc::new(deformer.stream()?)
                };
                changes.push(Update {
                    key: id,
                    geo,
                    deformer,
                    pose,
                    stream,
                });
            }
        }
        // Each batch is atomic: publish only after all its dispatches are accepted.
        // Keep previously submitted receipts even if recording a later batch fails.
        let mut rest = changes.as_slice();
        while !rest.is_empty() {
            let mut joints = 0;
            let count = rest
                .iter()
                .take(256)
                .take_while(|v| {
                    joints += v.pose.joints.len();
                    joints <= 131_072
                })
                .count();
            if count == 0 {
                return Err(NativeError::Recording("pose exceeds joint budget".into()));
            }
            let (batch, remaining) = rest.split_at(count);
            let jobs = batch
                .iter()
                .map(|u| deform::Binding {
                    deformer: u.deformer,
                    pose: u.pose,
                    output: &u.stream,
                })
                .collect::<Vec<_>>();
            pending.push(deform::evaluate_batch(&jobs)?);
            for u in batch {
                if let Some(live) = self.0.get_mut(&u.key)
                    && live.geometry.as_ptr() == Rc::as_ptr(u.geo)
                {
                    if !Rc::ptr_eq(&u.stream, &live.stream) {
                        live.pool
                            .push(std::mem::replace(&mut live.stream, u.stream.clone()));
                    }
                    live.ray_mesh.take();
                    live.pose.clone_from(u.pose);
                    live.revision = frame.revision;
                } else {
                    self.0.insert(
                        u.key,
                        Live {
                            geometry: Rc::downgrade(u.geo),
                            stream: u.stream.clone(),
                            pool: vec![],
                            seen: true,
                            ray_mesh: Default::default(),
                            pose: u.pose.clone(),
                            revision: frame.revision,
                        },
                    );
                }
            }
            rest = remaining;
        }
        self.0.retain(|_, s| s.seen);
        Ok(())
    }
    /// All views share a posed ray mesh until a new pose is published.
    /// Gather only eligible geometry, in queue order after deformation.
    pub fn refit(
        &self,
        model: &Model,
        meshes: &[Rc<Geometry>],
        frame: &RenderFrame,
        pages: &Residency,
        variant: Option<usize>,
        work: &mut Vec<NativeSubmission>,
    ) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut jobs = Vec::new();
        for obj in frame.instances.iter().filter(|o| o.visible) {
            let src = pages.source(obj.segment, model, meshes)?;
            let Some(node) = src.model.nodes.get(obj.source) else {
                continue;
            };
            for j in node.primitives.clone() {
                let key = (u64::from(obj.motion_key) << 32) | j as u64;
                if let Some(live) = self.0.get(&key)
                    && live.ray_mesh.get().is_none()
                    && src.model.materials[src.material(obj, j, variant)?].opaque_rays()
                {
                    jobs.push((live, &src.model.primitives[j], &src.meshes[j]));
                }
            }
        }
        for (pose, primitive, geometry) in jobs {
            if geometry.pose_source.get().is_none() {
                let _ = geometry.pose_source.set(pbr::trace::PoseSource::new(
                    &primitive.vertices,
                    &primitive.indices,
                )?);
            }
            let source = geometry
                .pose_source
                .get()
                .expect("initialized pose topology");
            let (mesh, receipt) = source.capture(&pose.stream)?;
            work.push(receipt);
            let _ = pose.ray_mesh.set(mesh);
        }
        Ok(())
    }
    pub fn posed(&self, id: u64) -> Option<&pbr::trace::GpuPose> {
        self.0.get(&id)?.ray_mesh.get()
    }
    pub fn get(&self, id: u64) -> Option<&Rc<Stream>> {
        self.0.get(&id).map(|s| &s.stream)
    }
}
#[test]
fn animation_lod_only_skips_small_projected_poses() {
    let data = [Some(update::Extent {
        center: Vec3::ZERO,
        half: Vec3::splat(0.5),
        morph: vec![(-Vec3::splat(8.), Vec3::splat(8.))],
    })];
    let sampling = Sampling {
        view: tileink::scene3d::View::default(),
        height: 720,
        bounds: &data,
    };
    let rate = |distance, weight| {
        sampling.interval(
            &crate::Instance {
                segment: None,
                world: glam::Mat4::from_translation(-Vec3::Z * distance),
                source: 0,
                motion_key: 1,
                id: 1,
                material: None,
                visible: true,
            },
            &Pose {
                weights: vec![weight],
                ..Default::default()
            },
        )
    };
    assert_eq!(rate(0., 0.), 1);
    assert_eq!(rate(40., 0.), 2);
    assert_eq!(rate(200., 0.), 4);
    assert_eq!(rate(-4., 0.), 1);
    assert_eq!(rate(200., -1.), 1);
    assert_eq!(rate(200., 1.), 1);
}
