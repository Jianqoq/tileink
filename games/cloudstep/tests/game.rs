use bevy_ecs::prelude::Entity;
use bevy_input::{
    ButtonState,
    keyboard::{Key, KeyCode as K, KeyboardInput},
};
use cloudstep::{Game, Run, Screen, Silent};
use std::time::Duration;
use tileink_runtime::{
    bevy_tileink::RenderFrame, input::Input, playback::Playback, project::Project,
};
fn key(play: &mut Playback, code: K, down: bool) {
    play.input(Input::Key(KeyboardInput {
        key_code: code,
        logical_key: Key::Character(format!("{code:?}").into()),
        state: if down {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    }));
}
fn frame(play: &mut Playback) {
    play.advance(Duration::from_nanos(16_666_667));
}
fn position(p: &Playback) -> glam::Vec3 {
    p.world().unwrap().resource::<RenderFrame>().instances[0]
        .world
        .w_axis
        .truncate()
}
fn menu() -> anyhow::Result<Playback> {
    with_slot(None)
}
fn with_slot(path: Option<std::path::PathBuf>) -> anyhow::Result<Playback> {
    let s = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    let mut play = Playback::default();
    assert!(play.play_with(&s, |app| {
        app.insert_resource(Silent);
        app.insert_resource(cloudstep::SaveSlot(path));
    }));
    assert_eq!(play.world().unwrap().resource::<Run>().total, 5);
    Ok(play)
}
fn tap(play: &mut Playback, k: K) {
    key(play, k, true);
    frame(play);
    key(play, k, false);
}
fn start() -> anyhow::Result<Playback> {
    let mut p = menu()?;
    tap(&mut p, K::Enter);
    assert_eq!(p.world().unwrap().resource::<Run>().screen, Screen::Playing);
    Ok(p)
}
#[test]
fn menus_freeze_and_resume_the_run() -> anyhow::Result<()> {
    let mut p = menu()?;
    let origin = position(&p);
    key(&mut p, K::KeyW, true);
    for _ in 0..30 {
        frame(&mut p);
    }
    assert_eq!(position(&p), origin);
    tap(&mut p, K::Enter);
    for _ in 0..15 {
        frame(&mut p);
    }
    tap(&mut p, K::KeyP);
    let paused = position(&p);
    assert!(paused.z < origin.z);
    let before = p.world().unwrap().resource::<Run>().elapsed;
    for _ in 0..40 {
        frame(&mut p);
    }
    assert_eq!(position(&p), paused);
    assert_eq!(p.world().unwrap().resource::<Run>().elapsed, before);
    tap(&mut p, K::KeyP);
    for _ in 0..5 {
        frame(&mut p);
    }
    assert!(position(&p).z < paused.z);
    Ok(())
}
#[test]
fn a_guard_chases_and_drains_health_until_retry() -> anyhow::Result<()> {
    let mut p = start()?;
    key(&mut p, K::KeyW, true);
    for i in 0..72 {
        if i == 31 {
            key(&mut p, K::Space, true);
        }
        frame(&mut p);
    }
    key(&mut p, K::Space, false);
    key(&mut p, K::KeyW, false);
    for _ in 0..230 {
        frame(&mut p);
    }
    let r = p.world().unwrap().resource::<Run>();
    assert_eq!(
        (r.screen, r.health, r.cleared),
        (Screen::Down, 0, 0),
        "pos {:?}",
        position(&p)
    );
    tap(&mut p, K::Enter);
    frame(&mut p);
    let r = p.world().unwrap().resource::<Run>();
    assert_eq!((r.screen, r.health, r.count), (Screen::Playing, 3, 0));
    Ok(())
}
#[test]
fn crossing_the_edge_respawns_and_restart_clears_progress() -> anyhow::Result<()> {
    let mut play = start()?;
    key(&mut play, K::KeyA, true);
    for _ in 0..95 {
        frame(&mut play);
    }
    assert_eq!(play.world().unwrap().resource::<Run>().falls, 1);
    key(&mut play, K::KeyR, true);
    frame(&mut play);
    assert_eq!(play.world().unwrap().resource::<Run>().falls, 0);
    assert!((position(&play).z - 1.4).abs() < 0.01);
    Ok(())
}
#[test]
fn complete_the_course_with_real_preview_input() -> anyhow::Result<()> {
    let mut p = start()?;
    let mut left = false;
    let mut right = false;
    key(&mut p, K::KeyW, true);
    for (i, (x, z)) in [
        (-0.85, -6.5),
        (0.55, -11.9),
        (1.8, -17.4),
        (-0.1, -23.),
        (-1.4, -28.5),
        (0., -35.),
    ]
    .into_iter()
    .enumerate()
    {
        let mut jumped = false;
        for _ in 0..120 {
            let pos = position(&p);
            if pos.z <= z + 0.05 {
                break;
            }
            let a = pos.x > x + 0.4;
            let d = pos.x < x - 0.4;
            if a != left {
                key(&mut p, K::KeyA, a);
                left = a;
            }
            if d != right {
                key(&mut p, K::KeyD, d);
                right = d;
            }
            let jump = !jumped && pos.z - z < 4.8;
            if jump {
                key(&mut p, K::Space, true);
                jumped = true
            }
            let pulse = p.world().unwrap().resource::<Run>().pulse == 0.;
            if pulse {
                key(&mut p, K::KeyE, true);
            }
            frame(&mut p);
            if pulse {
                key(&mut p, K::KeyE, false);
            }
            if jump {
                key(&mut p, K::Space, false)
            }
            if p.world().unwrap().resource::<Run>().screen == Screen::Summit {
                break;
            }
        }
        let r = p.world().unwrap().resource::<Run>();
        assert_eq!(r.falls, 0, "leg {i}, {:?}", position(&p));
        assert_eq!(r.count, (i + 1).min(5), "leg {i}, {:?}", position(&p));
    }
    let r = p.world().unwrap().resource::<Run>();
    assert_eq!(r.cleared, 3);
    assert_eq!(r.screen, Screen::Summit);
    tap(&mut p, K::Enter);
    frame(&mut p);
    let next = p.world().unwrap().resource::<Run>();
    assert!(next.night && next.screen == Screen::Playing && next.count == 0);

    key(&mut p, K::KeyR, true);
    frame(&mut p);
    frame(&mut p);
    let r = p.world().unwrap().resource::<Run>();
    assert_eq!(
        (r.screen, r.count, r.cleared, r.health),
        (Screen::Playing, 0, 0, 3)
    );
    Ok(())
}
#[test]
fn hidden_objectives_stay_inactive_across_restarts() -> anyhow::Result<()> {
    let mut s = Project::open(env!("CARGO_MANIFEST_DIR"))?
        .load::<Game>()?
        .activate();
    for name in ["Cloud guardian", "Prism 1"] {
        let i = (0..s.scene.len())
            .find(|&i| s.scene.name(i) == name)
            .unwrap();
        s.scene.toggle(i);
    }
    let mut p = Playback::default();
    assert!(p.play_with(&s, |app| {
        app.insert_resource(Silent);
    }));
    tap(&mut p, K::Enter);
    for _ in 0..2 {
        let run = p.world().unwrap().resource::<Run>();
        assert_eq!((run.guards, run.total), (2, 4));
        tap(&mut p, K::KeyR);
        frame(&mut p);
    }
    Ok(())
}

#[test]
fn dash_is_spent_until_landing_and_reuses_the_fragment_pool() -> anyhow::Result<()> {
    let mut p = start()?;
    fn instances(p: &Playback) -> &[tileink_runtime::bevy_tileink::Instance] {
        &p.world().unwrap().resource::<RenderFrame>().instances
    }
    let total = instances(&p).len();
    let active = instances(&p).iter().filter(|i| i.visible).count();
    tap(&mut p, K::Space);
    for _ in 0..12 {
        frame(&mut p);
    }
    tap(&mut p, K::ShiftLeft);
    assert!(p.world().unwrap().resource::<Run>().dash > 0.);
    assert!(instances(&p).iter().filter(|i| i.visible).count() > active);
    for _ in 0..13 {
        frame(&mut p);
    }
    tap(&mut p, K::ShiftLeft);
    assert_eq!(p.world().unwrap().resource::<Run>().dash, 0.);
    for _ in 0..100 {
        frame(&mut p);
    }
    assert!(!p.world().unwrap().resource::<Run>().dash_spent);
    assert_eq!(instances(&p).len(), total);
    Ok(())
}

#[test]
fn moonrise_can_resume_a_checkpoint_and_reach_the_last_gate() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("slot.json");
    let mut p = with_slot(Some(file.clone()))?;
    tap(&mut p, K::Digit2);
    assert!(p.world().unwrap().resource::<Run>().night);
    for (index, (x, z)) in [
        (2.45, -8.6),
        (-0.85, -16.),
        (-3., -24.),
        (0.45, -31.7),
        (3., -39.2),
        (0., -48.2),
    ]
    .into_iter()
    .enumerate()
    {
        key(&mut p, K::KeyW, true);
        let (mut left, mut right) = (false, false);
        let mut jump = None;
        for i in 0..140 {
            let pos = position(&p);
            if pos.z <= z + 0.12 {
                break;
            }
            let a = pos.x > x + 0.46;
            let d = pos.x < x - 0.46;
            if a != left {
                key(&mut p, K::KeyA, a);
                left = a;
            }
            if d != right {
                key(&mut p, K::KeyD, d);
                right = d;
            }
            if jump.is_none() && (pos.z - z < 6.7 || (index > 0 && i == 18)) {
                jump = Some(i);
            }
            let keys = [
                (K::Space, jump == Some(i)),
                (K::ShiftLeft, jump == Some(i - 20)),
                (K::KeyE, p.world().unwrap().resource::<Run>().pulse == 0.),
            ];
            for (k, yes) in keys {
                if yes {
                    key(&mut p, k, true);
                }
            }
            frame(&mut p);
            for (k, yes) in keys {
                if yes {
                    key(&mut p, k, false);
                }
            }
            if p.world().unwrap().resource::<Run>().screen == Screen::Summit {
                break;
            }
        }
        for k in [K::KeyA, K::KeyD, K::KeyW] {
            key(&mut p, k, false);
        }
        for _ in 0..15 {
            frame(&mut p);
        }
        let r = p.world().unwrap().resource::<Run>();
        assert_eq!(
            (r.falls, r.count),
            (0, (index + 1).min(5)),
            "leg {index} at {:?}, cleared {}",
            position(&p),
            r.cleared
        );
        if index == 1 {
            let time = r.elapsed;
            let guards = r.cleared;
            tap(&mut p, K::KeyP);
            p.stop();
            p = with_slot(Some(file.clone()))?;
            tap(&mut p, K::Enter);
            frame(&mut p);
            let restored = p.world().unwrap().resource::<Run>();
            assert!(restored.night && restored.elapsed >= time - 0.02);
            assert_eq!((restored.count, restored.cleared), (2, guards));
            assert!((position(&p).z - z).abs() < 0.05);
        }
    }
    let r = p.world().unwrap().resource::<Run>();
    assert_eq!((r.screen, r.cleared), (Screen::Summit, 3));
    let profile: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
    assert!(profile["resume"].is_null() && profile["best"][1].as_u64().unwrap() > 0);
    Ok(())
}
