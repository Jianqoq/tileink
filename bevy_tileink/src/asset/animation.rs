//! Decode glTF into Bevy clips. Targets use the source node index rather
//! than display names, which need not be unique or stable under editing.
use super::Primitive;
use anyhow::{Context, Result, ensure};
use bevy_animation::{AnimationTargetId, animated_field, gltf_curves::*, prelude::*};
use bevy_mesh::{Mesh, PrimitiveTopology, VertexAttributeValues, morph::MorphAttributes};
use bevy_transform::components::Transform;
use glam::{Mat4, Quat, Vec3, Vec4};
use gltf::animation::{Interpolation as I, util::ReadOutputs as Out};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub struct Rig {
    pub offset: usize,
    pub data: Arc<RigData>,
}
pub struct RigData {
    pub nodes: usize,
    pub skins: Vec<Skin>,
    pub weights: HashMap<usize, Vec<f32>>,
    pub clips: Vec<AnimationClip>,
}
pub struct Skin {
    pub node: usize,
    pub joints: Vec<usize>,
    pub inverse: Vec<Mat4>,
}
pub fn target(index: usize) -> AnimationTargetId {
    AnimationTargetId::from_name(&bevy_ecs::name::Name::new(index.to_string()))
}

pub(super) fn bind_mesh(
    base: &Primitive,
    p: &gltf::Primitive,
    buffers: &[Vec<u8>],
    count: usize,
    ids: &[usize],
) -> Result<Mesh> {
    let r = p.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, Default::default());
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        base.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        base.vertices.iter().map(|v| v.normal).collect::<Vec<_>>(),
    );
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_TANGENT,
        base.attributes
            .iter()
            .map(|a| a.tangent)
            .collect::<Vec<_>>(),
    );
    if let Some(joints) = r.read_joints(0) {
        let j: Vec<_> = joints.into_u16().collect();
        let w: Vec<_> = r
            .read_weights(0)
            .context("missing weights")?
            .into_f32()
            .collect();
        ensure!(
            j.len() == count
                && w.len() == count
                && r.read_joints(1).is_none()
                && r.read_weights(1).is_none()
                && w.iter().flatten().all(|v| v.is_finite() && *v >= 0.),
            "expected four or fewer joint influences per vertex"
        );
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(ids.iter().map(|&i| j[i]).collect()),
        );
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_WEIGHT,
            ids.iter().map(|&i| w[i]).collect::<Vec<_>>(),
        );
    }
    let mut targets = vec![];
    for (pos, normal, tangent) in r.read_morph_targets() {
        let data = [
            pos.map(Iterator::collect::<Vec<_>>),
            normal.map(Iterator::collect::<Vec<_>>),
            tangent.map(Iterator::collect::<Vec<_>>),
        ];
        ensure!(
            data.iter()
                .flatten()
                .all(|v| v.len() == count && v.iter().flatten().all(|x| x.is_finite())),
            "invalid morph target"
        );
        for &i in ids {
            let v = data
                .each_ref()
                .map(|stream| stream.as_ref().map_or(Vec3::ZERO, |v| Vec3::from(v[i])));
            targets.push(MorphAttributes::from(v));
        }
    }
    if !targets.is_empty() {
        mesh.set_morph_targets(targets);
    }
    Ok(mesh)
}
pub(super) fn read(
    g: &gltf::Gltf,
    buffers: &[Vec<u8>],
    ids: &HashMap<usize, usize>,
    nodes: &[super::Node],
    primitives: &[Primitive],
) -> Result<Vec<Rig>> {
    let mut data = RigData {
        nodes: ids.len(),
        weights: Default::default(),
        skins: vec![],
        clips: vec![],
    };
    for n in g.nodes() {
        let Some(&node) = ids.get(&n.index()) else {
            continue;
        };
        if let Some(skin) = n.skin() {
            let joints = skin
                .joints()
                .map(|j| {
                    ids.get(&j.index())
                        .copied()
                        .context("joint outside active scene")
                })
                .collect::<Result<Vec<_>>>()?;
            let inverse = skin
                .reader(|b| buffers.get(b.index()).map(Vec::as_slice))
                .read_inverse_bind_matrices()
                .map(|v| v.map(|a| Mat4::from_cols_array_2d(&a)).collect::<Vec<_>>())
                .unwrap_or_else(|| vec![Mat4::IDENTITY; joints.len()]);
            ensure!(
                !joints.is_empty()
                    && inverse.len() == joints.len()
                    && inverse.iter().all(|m| m.is_finite()),
                "invalid inverse bind matrices"
            );
            // A mesh can be shared by nodes with different palettes. Check
            // the actual remapped vertices of every primitive for this skin.
            let parts = &primitives[nodes[node].primitives.clone()];
            ensure!(!parts.is_empty(), "skin requires a mesh");
            for part in parts {
                let mesh = part.bind.as_ref().context("missing joint streams")?;
                let (
                    Some(VertexAttributeValues::Uint16x4(indices)),
                    Some(VertexAttributeValues::Float32x4(weights)),
                ) = (
                    mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
                    mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
                )
                else {
                    anyhow::bail!("missing joint streams")
                };
                ensure!(
                    indices
                        .iter()
                        .flatten()
                        .zip(weights.iter().flatten())
                        .all(|(&j, &w)| w == 0. || (j as usize) < joints.len()),
                    "joint outside skin palette"
                );
            }
            data.skins.push(Skin {
                node,
                joints,
                inverse,
            });
        }
        if let Some(m) = n.mesh() {
            let count = m
                .primitives()
                .next()
                .map_or(0, |p| p.morph_targets().count());
            ensure!(
                m.primitives().all(|p| p.morph_targets().count() == count)
                    && m.weights().is_none_or(|w| w.len() == count)
                    && n.weights().is_none_or(|w| w.len() == count),
                "all mesh primitives must use the same morph width"
            );
            if count > 0 {
                let w = n
                    .weights()
                    .or_else(|| m.weights())
                    .map_or_else(|| vec![0.; count], |v| v.to_vec());
                ensure!(
                    w.len() == count
                        && count <= bevy_mesh::morph::MAX_MORPH_WEIGHTS
                        && w.iter().all(|x| x.is_finite()),
                    "invalid morph weights"
                );
                data.weights.insert(node, w);
            }
        }
    }
    for animation in g.animations() {
        let mut clip = AnimationClip::default();
        let mut channels = std::collections::HashSet::new();
        for ch in animation.channels() {
            let Some(&index) = ids.get(&ch.target().node().index()) else {
                continue;
            };
            ensure!(
                channels.insert((index, ch.target().property() as u32)),
                "duplicate animation channel"
            );
            let id = target(index);
            let r = ch.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let mut t = r
                .read_inputs()
                .context("missing keyframe times")?
                .collect::<Vec<_>>();
            ensure!(
                !t.is_empty()
                    && t.iter().all(|v| v.is_finite() && *v >= 0.)
                    && t.windows(2).all(|p| p[0] < p[1]),
                "invalid animation times"
            );
            let mut mode = ch.sampler().interpolation();
            let cubic = mode == I::CubicSpline;
            let count = t.len() * if cubic { 3 } else { 1 };
            // A single key describes a constant channel. Bevy's uneven curves need two samples.
            let single = t.len() == 1;
            if single {
                mode = I::Step;
                t.push(t[0] + 0.0001);
            }
            macro_rules! channel {
                ($field:ident,$data:expr,$cubic:ident,$convert:expr) => {{
                    let mut values = $data.collect::<Vec<_>>();
                    ensure!(
                        values.len() == count && values.iter().all(|v| v.is_finite()),
                        "invalid animation values"
                    );
                    if single {
                        values = vec![values[usize::from(cubic)]; 2];
                    }
                    let field = animated_field!(Transform::$field);
                    match mode {
                        I::Linear => clip.add_curve_to_target(
                            id,
                            AnimatableCurve::new(
                                field,
                                AnimatableKeyframeCurve::new(t.into_iter().zip(values))?,
                            ),
                        ),
                        I::Step => clip.add_curve_to_target(
                            id,
                            AnimatableCurve::new(
                                field,
                                SteppedKeyframeCurve::new(t.into_iter().zip(values))?,
                            ),
                        ),
                        I::CubicSpline => clip.add_curve_to_target(
                            id,
                            AnimatableCurve::new(
                                field,
                                $cubic::new(t, values.into_iter().map($convert))?,
                            ),
                        ),
                    }
                }};
            }
            match r.read_outputs().context("missing animation samples")? {
                Out::Translations(v) => {
                    channel!(translation, v.map(Vec3::from), CubicKeyframeCurve, |v| v)
                }
                Out::Scales(v) => channel!(scale, v.map(Vec3::from), CubicKeyframeCurve, |v| v),
                Out::Rotations(v) => channel!(
                    rotation,
                    v.into_f32().map(Quat::from_array),
                    CubicRotationCurve,
                    |v: Quat| Vec4::from_array(v.to_array())
                ),
                Out::MorphTargetWeights(v) => {
                    let width = data.weights.get(&index).context("no morph targets")?.len();
                    let mut w = v.into_f32().collect::<Vec<_>>();
                    ensure!(
                        w.len() == count * width && w.iter().all(|x| x.is_finite()),
                        "invalid morph channel"
                    );
                    if single {
                        let start = usize::from(cubic) * width;
                        w = w[start..start + width].repeat(2);
                    }
                    match mode {
                        I::Linear => clip.add_curve_to_target(
                            id,
                            WeightsCurve(WideLinearKeyframeCurve::new(t, w)?),
                        ),
                        I::Step => clip.add_curve_to_target(
                            id,
                            WeightsCurve(WideSteppedKeyframeCurve::new(t, w)?),
                        ),
                        I::CubicSpline => clip.add_curve_to_target(
                            id,
                            WeightsCurve(WideCubicKeyframeCurve::new(t, w)?),
                        ),
                    }
                }
            }
        }
        if clip.duration() > 0. {
            data.clips.push(clip)
        }
    }
    if data.clips.is_empty() && data.skins.is_empty() && data.weights.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![Rig {
        offset: 0,
        data: Arc::new(data),
    }])
}
