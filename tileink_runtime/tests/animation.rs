use bevy_tileink::RenderFrame;
use serde_json::json;
use std::time::Duration;
use tileink_runtime::{asset::Model, playback::Playback, studio::Studio};
fn fixture(dir: &tempfile::TempDir) -> anyhow::Result<std::path::PathBuf> {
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
    Ok(dir.path().join("rig.gltf"))
}
#[test]
fn persisted_placement_ids_cannot_alias_another_character() -> anyhow::Result<()> {
    use tileink_runtime::editor::Loaded;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("actors.tkscene");
    let mut s = Loaded::open(fixture(&dir)?)?.activate();
    s.place_asset(0)?;
    s.save_scene(&path)?;
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let save = |doc: &serde_json::Value| std::fs::write(&path, serde_json::to_vec(doc).unwrap());
    doc["scene"]["nodes"][3]["placement"] = doc["scene"]["nodes"][1]["placement"].clone();
    save(&doc)?;
    assert!(
        Loaded::open(&path).is_err(),
        "two joints cannot occupy one rig slot"
    );

    // Imported documents may use independent placement and entity ID spaces.
    for i in 2..4 {
        doc["scene"]["nodes"][i]["placement"] = json!(5);
    }
    save(&doc)?;
    let mut s = Loaded::open(&path)?.activate();
    s.place_asset(0)?;
    s.save_scene(&path)?;
    let mut play = Playback::default();
    assert!(play.play(&Loaded::open(&path)?.activate()));
    let frame = play.world().unwrap().resource::<RenderFrame>();
    for i in [0, 2, 4] {
        assert_eq!(frame.poses[&frame.instances[i].motion_key].joints.len(), 1);
    }
    Ok(())
}

#[test]
fn partial_placement_never_borrows_another_characters_joints() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Studio::new(Model::load(fixture(&dir)?)?);
    s.place_asset(0)?;
    s.selected = 1;
    s.delete_selected()?;
    let mut p = Playback::default();
    p.play(&s);
    let f = p.world().unwrap().resource::<RenderFrame>();
    assert!(f.poses[&f.instances[0].motion_key].joints.is_empty());
    assert_eq!(f.poses[&f.instances[1].motion_key].joints.len(), 1);
    Ok(())
}

#[test]
fn changing_animation_channels_requires_rebinding() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = fixture(&dir)?;
    let mut s = tileink_runtime::editor::Loaded::open(&path)?.activate();
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    // Same number of clips, keys, joints and target nodes. A sampled
    // translation cannot be left behind after changing to scale.
    doc["animations"][0]["channels"][1]["target"]["path"] = json!("scale");
    std::fs::write(&path, serde_json::to_vec(&doc)?)?;
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    Ok(())
}

#[test]
fn each_primitive_must_match_the_node_morph_width() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = fixture(&dir)?;
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let list = doc["meshes"][0]["primitives"].as_array_mut().unwrap();
    list.push(list[0].clone());
    std::fs::write(&path, serde_json::to_vec(&doc)?)?;
    let s = tileink_runtime::editor::Loaded::open(&path)?.activate();
    doc["meshes"][0]["primitives"][1]["targets"] = json!([{"POSITION":2},{"POSITION":2}]);
    std::fs::write(&path, serde_json::to_vec(&doc)?)?;
    assert!(s.sources().decode(true, false).is_err());
    Ok(())
}

#[test]
fn joints_must_fit_the_bound_skin_before_publishing() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = fixture(&dir)?;
    let s = tileink_runtime::editor::Loaded::open(&path)?.activate();
    let file = dir.path().join("rig.bin");
    let mut data = std::fs::read(&file)?;
    let i = data.len() - 12;
    data[i] = 1;
    std::fs::write(file, data)?;
    assert!(s.sources().decode(true, false).is_err());
    Ok(())
}

#[test]
fn incompatible_reload_keeps_previous_rig() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = fixture(&dir)?;
    let mut s = tileink_runtime::editor::Loaded::open(&path)?.activate();
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    json.as_object_mut().unwrap().remove("skins");
    json["nodes"][0].as_object_mut().unwrap().remove("skin");
    std::fs::write(&path, serde_json::to_vec(&json)?)?;
    assert!(s.apply_reload(s.sources().decode(true, false)?).is_err());
    assert_eq!(s.model.rigs[0].data.skins.len(), 1);
    Ok(())
}
#[test]
fn compatible_reload_resamples_paused_clip() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = fixture(&dir)?;
    let mut s = tileink_runtime::editor::Loaded::open(&path)?.activate();
    let mut p = Playback::default();
    p.play(&s);
    p.advance(Duration::from_millis(80));
    p.pause();
    p.seek_animation(false, 0.2);
    let height = |p: &Playback| {
        p.world()
            .unwrap()
            .resource::<RenderFrame>()
            .poses
            .values()
            .next()
            .unwrap()
            .joints[0]
            .w_axis
            .y
    };
    let y = height(&p);
    let file = dir.path().join("rig.bin");
    let mut data = std::fs::read(&file)?;
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let at = doc["bufferViews"][5]["byteOffset"].as_u64().unwrap() as usize + 16;
    data[at..at + 4].copy_from_slice(&4_f32.to_le_bytes());
    std::fs::write(file, data)?;
    s.apply_reload(s.sources().decode(true, false)?)?;
    p.reload_assets(&s);
    assert!(y > 0. && (height(&p) - y * 2.).abs() < 1e-4);
    Ok(())
}
#[derive(bevy_ecs::prelude::Resource, Default)]
struct Counter(u32);

#[test]
fn gltf_animation_advances_morph_and_joint_and_seeks_while_paused() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let studio = Studio::new(Model::load(fixture(&dir)?)?);
    let mut play = Playback::default();
    assert!(play.play_with(&studio, |a| {
        a.init_resource::<Counter>().add_systems(
            bevy_app::Update,
            |mut count: bevy_ecs::prelude::ResMut<Counter>| count.0 += 1,
        );
    }));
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
    let prior = play.world().unwrap().resource::<Counter>().0;
    assert!(play.seek_animation(false, 0.25));
    assert_eq!(play.ticks(), ticks);
    assert_eq!(play.world().unwrap().resource::<Counter>().0, prior);
    let next = position(&play);
    assert!((next[0] - p[0] - 0.25).abs() < 1e-4, "{next:?}");
    assert!(!play.seek_animation(false, f32::NAN));
    assert!(play.stop());
    assert_eq!(studio.model.primitives[0].vertices[0].position, [0.; 3]);
    Ok(())
}
