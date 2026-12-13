//! A procedural six-joint runner. One shared palette per animation phase
//! isolates the cost of vertex traffic from the cost of independent poses.
use super::{
    AddressMode, Mat4, Mesh, NativeContext, NativeSubmission, TestResult, Vec3, Vertex, deform, pbr,
};
use deform::{Deformer, Influence, MorphDelta, Pose, Stream};
pub struct Crowd {
    pub mesh: Mesh,
    deform: Deformer,
    pub phases: Vec<Stream>,
}
#[derive(Default)]
struct Runner {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    skin: Vec<Influence>,
    morph: Vec<MorphDelta>,
}
fn runner() -> Runner {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut skin = Vec::new();
    let mut morph = Vec::new();
    for (bone, (center, size)) in [
        ([0., 0.045, 0.], [0.28, 0.34, 0.17]),
        ([0., 0.321, 0.], [0.21, 0.21, 0.21]),
        ([-0.2, 0.04, 0.], [0.095, 0.32, 0.1]),
        ([0.2, 0.04, 0.], [0.095, 0.32, 0.1]),
        ([-0.078, -0.27, 0.], [0.115, 0.33, 0.12]),
        ([0.078, -0.27, 0.], [0.115, 0.33, 0.12]),
    ]
    .into_iter()
    .enumerate()
    {
        for (normal, right) in [
            (Vec3::Z, Vec3::X),
            (-Vec3::Z, -Vec3::X),
            (Vec3::X, -Vec3::Z),
            (-Vec3::X, Vec3::Z),
            (Vec3::Y, Vec3::X),
            (-Vec3::Y, Vec3::X),
        ] {
            let offset = vertices.len() as u32;
            for [u, v] in [[0., 0.], [1., 0.], [1., 1.], [0., 1.]] {
                let p = (normal * 0.5 + right * (u - 0.5) + normal.cross(right) * (v - 0.5))
                    * Vec3::from(size);
                vertices.push(Vertex {
                    position: (Vec3::from(center) + p).to_array(),
                    normal: normal.to_array(),
                    uv: [u, v],
                });
                skin.push(Influence {
                    joints: [bone as u16, 0, 0, 0],
                    weights: [1., 0., 0., 0.],
                });
                morph.push(MorphDelta {
                    position: if bone == 0 {
                        [p.x * 0.06, 0., p.z * 0.12]
                    } else {
                        [0.; 3]
                    },
                    ..Default::default()
                });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| offset + i));
        }
    }
    Runner {
        vertices,
        indices,
        skin,
        morph,
    }
}

impl Crowd {
    pub fn new(ctx: &NativeContext, count: usize) -> TestResult<Self> {
        let Runner {
            vertices,
            indices,
            skin,
            morph,
        } = runner();
        let attrs = vec![pbr::Attributes::default(); vertices.len()];
        let mesh = Mesh::with_attributes(ctx, &vertices, &indices, &attrs)?;
        let (deform, upload) = Deformer::upload(ctx, &vertices, &attrs, &skin, &morph)?;
        upload.wait()?;
        let phases = std::iter::repeat_with(|| deform.stream())
            .take(count)
            .collect::<Result<_, _>>()?;
        Ok(Self {
            mesh,
            deform,
            phases,
        })
    }
    pub fn animate(&self, frame: usize) -> TestResult<Vec<NativeSubmission>> {
        let mut poses = Vec::with_capacity(self.phases.len());
        let mut pose = Pose {
            joints: vec![Mat4::IDENTITY; 6],
            weights: vec![0.],
            ..Pose::default()
        };
        for i in 0..self.phases.len() {
            let time =
                frame as f32 * 0.12 + i as f32 * std::f32::consts::TAU / self.phases.len() as f32;
            let bob = Mat4::from_translation(Vec3::Y * (0.024 * time.sin().abs()));
            let swing = |pivot, angle| {
                bob * Mat4::from_translation(Vec3::Y * pivot)
                    * Mat4::from_rotation_x(angle)
                    * Mat4::from_translation(-Vec3::Y * pivot)
            };
            let delta = time.sin() * 0.7;
            pose.joints.copy_from_slice(&[
                bob,
                bob,
                swing(0.2, delta),
                swing(0.2, -delta),
                swing(-0.11, -delta),
                swing(-0.11, delta),
            ]);
            pose.weights[0] = 0.5 + 0.5 * (time * 0.3).cos();
            poses.push(pose.clone());
        }
        let jobs = poses
            .iter()
            .zip(&self.phases)
            .map(|(pose, output)| deform::Binding {
                deformer: &self.deform,
                pose,
                output,
            })
            .collect::<Vec<_>>();
        Ok(vec![deform::evaluate_batch(&jobs)?])
    }
}

pub fn materials() -> Vec<pbr::Material> {
    (0..16)
        .map(|id| {
            let t = id as f32 / 15.;
            let mut material = pbr::Material {
                color: [0.18 + t * 0.7, 0.6, 1. - t * 0.8, 1.],
                metallic: t,
                roughness: 0.16 + t * 0.66,
                sheen: [0.14, 0.16, 0.2],
                sheen_roughness: 0.4,
                anisotropy: 0.6,
                rotation: t * 2.,
                clearcoat: 0.4,
                coat_roughness: 0.2,
                iridescence: 0.3,
                ..Default::default()
            };
            for (slot, image) in [
                (pbr::Slot::Base, 0),
                (pbr::Slot::Normal, 1),
                (pbr::Slot::Surface, 0),
            ] {
                material.maps[slot as usize] = Some(pbr::Map {
                    image,
                    uv: 0,
                    address: [AddressMode::Repeat; 2],
                    nearest: false,
                    minification: pbr::Minification::LinearMipLinear,
                    offset: [0.; 2],
                    scale: [1.; 2],
                    rotation: 0.,
                });
            }
            material
        })
        .collect()
}

#[test]
fn runner_covers_all_joints_with_outward_faces_and_a_torso_morph() {
    let r = runner();
    assert_eq!(r.vertices.len(), 144);
    assert_eq!(r.skin.len(), r.vertices.len());
    assert_eq!(r.morph.len(), r.vertices.len());
    for (i, b) in r.skin.iter().enumerate() {
        assert_eq!(b.joints[0] as usize, i / 24);
        assert_eq!(b.weights.iter().sum::<f32>(), 1.);
        assert_eq!(r.morph[i].position != [0.; 3], i < 24);
    }
    assert_eq!(r.indices.len(), 72 * 3);
    for face in r.indices.chunks_exact(3) {
        let v = |i: usize| Vec3::from(r.vertices[face[i] as usize].position);
        assert!(
            (v(1) - v(0))
                .cross(v(2) - v(0))
                .dot(Vec3::from(r.vertices[face[0] as usize].normal))
                > 0.
        );
    }
}
