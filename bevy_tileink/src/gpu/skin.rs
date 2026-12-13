//! One output per visible primitive and motion identity. Both viewports sample
//! it, but keep independent TAA history and submission retirement.
use super::*;
use bevy_mesh::{Mesh as BevyMesh, VertexAttributeValues as V};
use std::{collections::HashMap, rc::Weak};
use tileink::scene3d::deform::{Deformer, Influence, MorphDelta, Pose, Stream};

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
    let model = frame.native_model.take().unwrap();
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
    let meshes = [Rc::new(Geometry::new(&ctx, &model.primitives[0], 0)?)];
    let mut streams = Streams::default();
    let mut work = Vec::new();
    let key = frame.instances[0].motion_key;
    let id = u64::from(key) << 32;
    streams.prepare(&frame, &model, &meshes, &mut work)?;
    let prior = streams.get(id).unwrap().clone();
    frame.poses.get_mut(&key).unwrap().weights[0] = f32::NAN;
    assert!(streams.prepare(&frame, &model, &meshes, &mut work).is_err());
    frame.poses.get_mut(&key).unwrap().weights[0] = 0.5;
    streams.prepare(&frame, &model, &meshes, &mut work)?;
    for receipt in work {
        receipt.wait()?;
    }
    assert!(Rc::ptr_eq(&prior, streams.get(id).unwrap()));
    Ok(())
}
struct Live {
    geometry: Weak<Geometry>,
    pose: Pose,
    stream: Rc<Stream>,
    pool: Vec<Rc<Stream>>,
    seen: bool,
}
#[derive(Default)]
pub(super) struct Streams(HashMap<u64, Live>);
impl Streams {
    pub fn prepare(
        &mut self,
        frame: &RenderFrame,
        model: &Model,
        meshes: &[Rc<Geometry>],
        pending: &mut Vec<NativeSubmission>,
    ) -> Result<()> {
        for live in self.0.values_mut() {
            live.seen = false
        }
        for obj in frame.instances.iter().filter(|o| o.visible) {
            let Some(pose) = frame.poses.get(&obj.motion_key) else {
                continue;
            };
            let Some(node) = model.nodes.get(obj.source) else {
                continue;
            };
            for j in node.primitives.clone() {
                let geo = &meshes[j];
                let Some(deformer) = &geo.deformer else {
                    continue;
                };
                let id = (u64::from(obj.motion_key) << 32) | j as u64;
                if let Some(live) = self.0.get_mut(&id)
                    && live.geometry.as_ptr() == Rc::as_ptr(geo)
                {
                    if &live.pose != pose {
                        // A viewport may have skipped several frames. Reuse only outputs
                        // that no viewport still references as its prior pose.
                        if Rc::strong_count(&live.stream) > 1 {
                            let fresh = if let Some(i) =
                                live.pool.iter().position(|s| Rc::strong_count(s) == 1)
                            {
                                live.pool.swap_remove(i)
                            } else {
                                Rc::new(deformer.stream()?)
                            };
                            // Publish only after validation and successful submission.
                            pending.push(deformer.evaluate(pose, &fresh)?);
                            live.pool.push(std::mem::replace(&mut live.stream, fresh));
                        } else {
                            pending.push(deformer.evaluate(pose, &live.stream)?);
                        }
                        live.pose.clone_from(pose);
                    }
                    live.seen = true;
                } else {
                    let stream = deformer.stream()?;
                    pending.push(deformer.evaluate(pose, &stream)?);
                    self.0.insert(
                        id,
                        Live {
                            geometry: Rc::downgrade(geo),
                            pose: pose.clone(),
                            stream: Rc::new(stream),
                            pool: vec![],
                            seen: true,
                        },
                    );
                }
            }
        }
        self.0.retain(|_, s| s.seen);
        Ok(())
    }
    pub fn get(&self, id: u64) -> Option<&Rc<Stream>> {
        self.0.get(&id).map(|s| &s.stream)
    }
}
