//! An ordinary Bevy App without Studio, gfx_ui, bevy_render or wgpu.
use bevy_app::{App, AppExit, Update};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_tileink::{
    SceneObject,
    asset::SharedModel,
    desktop::DesktopPlugin,
    window::{Overlay, Presented, WindowScene},
};
use bevy_transform::components::Transform;
use bevy_window::Window;
use peniko::{Color, kurbo::Rect};
use tileink::Radius;

fn main() -> AppExit {
    let smoke = std::env::args().any(|a| a == "--smoke");
    let mut app = App::new();
    app.add_plugins(DesktopPlugin {
        title: "Tileink · Bevy".into(),
        validation: smoke,
    });
    let model = bevy_tileink::sample();
    let mut nodes = Vec::new();
    for (i, node) in model.nodes.iter().enumerate() {
        let mut e = app.world_mut().spawn((
            SceneObject {
                id: i as u32 + 1,
                source: i,
                visible: true,
            },
            Transform::from_matrix(node.local),
        ));
        if let Some(parent) = node.parent {
            e.insert(ChildOf(nodes[parent]));
        }
        nodes.push(e.id());
    }
    let handle = app
        .world_mut()
        .resource_mut::<Assets<SharedModel>>()
        .add(SharedModel::from(model));
    app.insert_resource(WindowScene {
        model: handle,
        ..Default::default()
    })
    .insert_resource(Overlay::new(|c, _| {
        c.push_rect(
            Rect::new(15., 15., 64., 19.),
            Radius::ZERO,
            Color::from_rgba8(85, 210, 196, 255),
        );
    }))
    .add_systems(
        Update,
        |time: Res<bevy_time::Time>, mut items: Query<&mut Transform, Without<ChildOf>>| {
            for mut t in &mut items {
                t.rotate_y(time.delta_secs() * 0.75);
            }
        },
    );
    if smoke {
        let mut scene = app.world_mut().resource_mut::<WindowScene>();
        let rr = std::env::var_os("TILEINK_REQUIRE_RR").is_some();
        scene.settings.denoiser = if rr {
            bevy_tileink::Denoiser::Reconstruction
        } else {
            bevy_tileink::Denoiser::Nrd
        };
        scene.settings.ray_shadows = rr || std::env::var_os("TILEINK_REQUIRE_NRD").is_some();
        app.add_systems(Update, verify);
    }
    app.run()
}

fn verify(
    report: Res<Presented>,
    support: Res<bevy_tileink::ReconstructionSupport>,
    mut windows: Query<&mut Window>,
    mut exit: MessageWriter<AppExit>,
    mut progress: Local<(u32, u8)>,
    mut assets: ResMut<Assets<SharedModel>>,
    scene: Res<WindowScene>,
) {
    let (tries, phase) = &mut *progress;
    *tries += 1;
    let mut window = windows.single_mut().unwrap();
    match *phase {
        0 if report.frames >= 3 => {
            window.set_minimized(true);
            *phase = 1;
        }
        1 => {
            assets.get_mut(&scene.model).unwrap().materials[0].roughness = 0.68;
            *phase = 2;
        }
        2 => {
            window.set_minimized(false);
            *phase = 3;
        }
        3 if report.frames >= 7 => {
            window.resolution.set_physical_resolution(640, 400);
            *phase = 4;
        }
        _ => {}
    }
    if report.frames >= 10 && report.size == [640, 400] && *phase == 4 {
        // Validate the actual presentation device, which can enable fewer
        // optional features than an off-screen device on the same adapter.
        if std::env::var_os("TILEINK_REQUIRE_NRD").is_some() {
            assert!(support.nrd, "NRD unavailable on presentation queue");
        }
        if std::env::var_os("TILEINK_REQUIRE_RR").is_some() {
            assert!(support.dlss_rr, "NGX unavailable on presentation queue");
        }
        println!(
            "Presented {} frames after resize · {}",
            report.frames, report.stats
        );
        exit.write(AppExit::Success);
    } else if *tries > 120 {
        panic!(
            "window failed to present or resize at phase {}, {} frames, {:?}",
            *phase, report.frames, report.size
        );
    }
}
