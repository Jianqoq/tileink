use bevy_tileink::RenderFrame;
use serde_json::json;
use std::time::Duration;
use tileink_runtime::{asset::Model, playback::Playback, studio::Studio};
#[test]
fn gltf_animation_advances_morph_and_joint_and_seeks_while_paused() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut bytes = vec![];
    let mut views = vec![];
    let mut accessors = vec![];
    for (ty, data) in [
        ("VEC3", vec![0., 0., 0., 1., 0., 0., 0., 1., 0.]),
        ("VEC3", vec![0., 0., 1., 0., 0., 1., 0., 0., 1.]),
        ("VEC3", vec![1., 0., 0., 1., 0., 0., 1., 0., 0.]),
        ("SCALAR", vec![0., 1.]),
        ("SCALAR", vec![0., 1.]),
        ("VEC3", vec![0., 0., 0., 0., 2., 0.]),
        ("VEC4", vec![1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.]),
        ("JOINTS", vec![0.; 12]),
    ] {
        let offset = bytes.len();
        let joint = ty == "JOINTS";
        let count = data.len()
            / match ty {
                "SCALAR" => 1,
                "VEC3" => 3,
                _ => 4,
            };
        for x in data {
            if joint {
                bytes.push(0)
            } else {
                bytes.extend_from_slice(&(x as f32).to_le_bytes())
            }
        }
        accessors.push(json!({"bufferView":views.len(),"componentType":if joint{5121}else{5126},"count":count,"type":if joint{"VEC4"}else{ty}}));
        views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bytes.len()-offset}));
    }
    accessors[0]["min"] = json!([0, 0, 0]);
    accessors[0]["max"] = json!([1, 1, 0]);
    let doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],
 "nodes":[{"mesh":0,"skin":0},{}],"skins":[{"joints":[1]}],
 "buffers":[{"uri":"rig.bin","byteLength":bytes.len()}],"bufferViews":views,"accessors":accessors,
 "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"JOINTS_0":7,"WEIGHTS_0":6},"targets":[{"POSITION":2}]}]}],
 "animations":[{"channels":[{"sampler":0,"target":{"node":0,"path":"weights"}},{"sampler":1,"target":{"node":1,"path":"translation"}}],
 "samplers":[{"input":3,"output":4},{"input":3,"output":5}]}]});
    std::fs::write(dir.path().join("rig.bin"), bytes)?;
    std::fs::write(dir.path().join("rig.gltf"), serde_json::to_vec(&doc)?)?;
    let studio = Studio::new(Model::load(dir.path().join("rig.gltf"))?);
    let mut play = Playback::default();
    assert!(play.play(&studio));
    for _ in 0..4 {
        play.advance(Duration::from_millis(100));
    }
    let position = |play: &Playback| {
        let f = play.world().unwrap().resource::<RenderFrame>();
        let pose = &f.poses[&f.instances[0].motion_key];
        let p = pose.joints[0].transform_point3(glam::Vec3::X * pose.weights[0]);
        p.to_array()
    };
    let p = position(&play);
    assert!(p[0] > 0.1 && (p[1] - 2. * p[0]).abs() < 1e-4, "{p:?}");
    assert!(play.pause());
    let ticks = play.ticks();
    assert!(play.seek_animation(false, 0.25));
    assert_eq!(play.ticks(), ticks);
    let next = position(&play);
    assert!((next[0] - p[0] - 0.25).abs() < 1e-4, "{next:?}");
    assert!(!play.seek_animation(false, f32::NAN));
    assert!(play.stop());
    assert_eq!(studio.model.primitives[0].vertices[0].position, [0.; 3]);
    Ok(())
}
