use bevy_app::App;
use bevy_asset::Assets;
use bevy_camera::{Camera, Camera3d, visibility::Visibility};
use bevy_ecs::prelude::*;
use bevy_light::{DirectionalLight, PointLight, SpotLight};
use bevy_mesh::{Mesh, Mesh3d};
use bevy_shape::Cuboid;
use bevy_tileink::{RenderFrame, TileinkPlugin};
use bevy_transform::components::Transform;
use glam::Vec3;

#[test]
fn shared_mesh_and_cameras_follow_live_bevy_assets() {
    let mut a = App::new();
    a.add_plugins(TileinkPlugin);
    let h = a
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::default());
    let parent = a
        .world_mut()
        .spawn((Transform::from_xyz(1., 0., 0.), Visibility::Hidden))
        .id();
    let child = a
        .world_mut()
        .spawn((Mesh3d(h.clone()), ChildOf(parent)))
        .id();
    a.world_mut().spawn(Mesh3d(h.clone()));
    a.world_mut()
        .spawn((Camera3d::default(), Transform::from_xyz(0., 0., 5.)));
    a.world_mut().spawn((
        Camera3d::default(),
        Camera {
            order: 2,
            is_active: false,
            ..Default::default()
        },
    ));
    a.world_mut().spawn(PointLight::default());
    a.world_mut().spawn(SpotLight::default());
    a.world_mut().spawn(DirectionalLight::default());
    a.update();
    let f = a.world().resource::<RenderFrame>();
    assert_eq!(f.instances.len(), 2);
    assert_eq!(f.instances.iter().filter(|o| !o.visible).count(), 1);
    assert_eq!(f.lights.len(), 3);
    assert_eq!(
        f.native_camera.unwrap().camera.transform_point3(Vec3::ZERO),
        Vec3::NEG_Z * 5.
    );
    let model = f.native_model.clone().unwrap();
    assert_eq!(model.primitives.len(), 1);
    a.world_mut()
        .entity_mut(child)
        .insert(Transform::from_xyz(3., 0., 0.));
    a.world_mut().entity_mut(parent).insert(Visibility::Visible);
    a.update();
    let f = a.world().resource::<RenderFrame>();
    assert!(f.instances.iter().all(|o| o.visible));
    assert!(f.instances.iter().any(|o| o.world.w_axis.x == 4.));
    assert!(std::ptr::eq(&*model, f.native_model.as_deref().unwrap()));
    a.world_mut().resource_mut::<Assets<Mesh>>().remove(h.id());
    a.update();
    assert!(a.world().resource::<RenderFrame>().instances.is_empty());
}

#[test]
fn mixed_native_and_authored_ids_remain_ordered() {
    let mut app = App::new();
    app.add_plugins(TileinkPlugin);
    for id in [1, u32::MAX - 2, u32::MAX] {
        app.world_mut().spawn((
            bevy_tileink::SceneObject {
                id,
                source: 0,
                visible: true,
            },
            Transform::default(),
        ));
    }
    let h = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::default());
    app.world_mut().spawn(Mesh3d(h.clone()));
    app.world_mut().spawn(Mesh3d(h));
    app.update();
    let f = app.world().resource::<RenderFrame>();
    assert_eq!(f.instances.len(), 5);
    assert!(f.instances.windows(2).all(|p| p[0].id < p[1].id));
}
#[test]
fn animated_bounds_cover_morph_motion_and_joint_translation()
-> Result<(), Box<dyn std::error::Error>> {
    use bevy_mesh::morph::{MorphAttributes, MorphWeights};
    use tileink::{NativeBackend, NativeContext, NativeContextOptions};
    let ctx = NativeContext::new(
        if cfg!(feature = "dx12") {
            NativeBackend::Dx12
        } else if cfg!(feature = "vulkan") {
            NativeBackend::Vulkan
        } else {
            NativeBackend::Metal
        },
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: cfg!(feature = "vulkan")
                && std::env::var_os("TILEINK_TEST_VALIDATION").is_some(),
        },
    )?;
    let mut app = App::new();
    app.add_plugins(TileinkPlugin);
    let mut mesh = Mesh::from(Cuboid::default());
    mesh.set_morph_targets(vec![
        MorphAttributes::new(
            Vec3::X * 10.,
            Vec3::ZERO,
            Vec3::ZERO
        );
        mesh.count_vertices()
    ]);
    let h = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    app.world_mut()
        .spawn((Mesh3d(h), MorphWeights::new(vec![-1.], None)?));
    app.update();
    let frame = app.world().resource::<RenderFrame>();
    let gpu = bevy_tileink::gpu::Gpu::new(&ctx, frame.native_model.as_ref().unwrap())?;
    let (c, r) = gpu.bounds(frame).unwrap();
    assert!((c.x + 10.).abs() < 0.01 && r < 1.);
    Ok(())
}
#[test]
fn morph_then_skin_per_instance_without_mutating_the_asset() {
    use bevy_mesh::{
        VertexAttributeValues as V,
        morph::{MeshMorphWeights, MorphAttributes, MorphWeights},
        skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    };
    use glam::{Mat4, Quat};
    let mut app = App::new();
    app.add_plugins(TileinkPlugin);
    let world = app.world_mut();
    let mut mesh = Mesh::from(Cuboid::default());
    let n = mesh.count_vertices();
    let V::Float32x3(p) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() else {
        panic!()
    };
    let initial = Vec3::from(p[0]);
    mesh.set_morph_targets(vec![
        MorphAttributes::new(Vec3::X, Vec3::ZERO, Vec3::ZERO);
        n
    ]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, V::Uint16x4(vec![[0; 4]; n]));
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1_f32, 0., 0., 0.]; n]);
    let h = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let poses = world
        .resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
        .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
    let joint = world
        .spawn(Transform::from_rotation(Quat::from_rotation_z(
            std::f32::consts::FRAC_PI_2,
        )))
        .id();
    let weights = world
        .spawn(MorphWeights::new(vec![0.5], None).unwrap())
        .id();
    world.spawn((
        Mesh3d(h.clone()),
        SkinnedMesh {
            inverse_bindposes: poses,
            joints: vec![joint],
        },
        MeshMorphWeights::Reference(weights),
    ));
    world.spawn(Mesh3d(h));
    app.update();
    let frame = app.world().resource::<RenderFrame>();
    let model = frame.native_model.clone().unwrap();
    assert_eq!(model.primitives.len(), 1);
    assert_eq!(model.primitives[0].vertices[0].position, initial.to_array());
    let pose = frame.poses.values().next().unwrap();
    assert_eq!(frame.poses.len(), 1);
    let deformed = pose.joints[0].transform_point3(initial + pose.weights[0] * Vec3::X);
    assert!(deformed.abs_diff_eq(Vec3::new(-initial.y, initial.x + 0.5, initial.z), 1e-5));
    app.world_mut()
        .entity_mut(joint)
        .insert(Transform::IDENTITY);
    app.update();
    let frame = app.world().resource::<RenderFrame>();
    assert!(std::ptr::eq(
        frame.native_model.as_deref().unwrap(),
        &*model
    ));
    assert_eq!(
        frame.poses.values().next().unwrap().joints[0],
        Mat4::IDENTITY
    );
}
#[test]
fn tileink_surface_asset_updates_without_a_render_app() {
    use bevy_tileink::{Surface3d, SurfaceMaterial, asset::Material};
    let mut a = App::new();
    a.add_plugins(TileinkPlugin);
    let h = a
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::default());
    let m = a
        .world_mut()
        .resource_mut::<Assets<SurfaceMaterial>>()
        .add(SurfaceMaterial {
            surface: Material {
                metallic: 0.32,
                roughness: 0.7,
                ..Default::default()
            },
            ..Default::default()
        });
    a.world_mut().spawn((Mesh3d(h), Surface3d(m.clone())));
    a.update();
    let f = a.world().resource::<RenderFrame>();
    let model = f.native_model.as_ref().unwrap();
    assert_eq!(model.materials[0].metallic, 0.32);
    a.world_mut()
        .resource_mut::<Assets<SurfaceMaterial>>()
        .get_mut(&m)
        .unwrap()
        .surface
        .metallic = 0.85;
    a.update();
    assert_eq!(
        a.world()
            .resource::<RenderFrame>()
            .native_model
            .as_ref()
            .unwrap()
            .materials[0]
            .metallic,
        0.85
    );
}
