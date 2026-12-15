#[path = "graphics.rs"]
mod graphics;
use bevy_input::{
    ButtonState,
    keyboard::{Key, KeyCode, KeyboardInput},
};
use std::{
    io::Write,
    time::{Duration, Instant},
};
use tileink_runtime::{bevy_tileink::RenderFrame, playback::Playback, project::Project};
fn input(p: &mut Playback, code: KeyCode, press: bool) {
    p.input(tileink_runtime::input::Input::Key(KeyboardInput {
        key_code: code,
        logical_key: Key::Character("k".into()),
        state: if press {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: None,
        repeat: false,
        window: bevy_ecs::prelude::Entity::PLACEHOLDER,
    }));
}
/// Freeze virtual time during the timing interval. Readbacks and scripted
/// motion are outside this interval. Compare like-for-like renderer cost.
pub fn capture<G: tileink_runtime::project::GameProject>(
    root: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut a = std::env::args().skip(1);
    let mut proj = Project::open(root)?;
    proj.scene = proj
        .root
        .join("scenes")
        .join(a.next().expect("expected a scene stem") + ".tkscene");
    let prefix = a.next().expect("expected a capture prefix");
    let mode = a.next().unwrap_or_default();
    // An opt-in live run measures updates to moving geometry and lighting.
    // Keep the ordinary comparison deterministic and free of simulation cost.
    let live = mode == "live";
    let mut studio = proj.load::<G>()?.activate();
    use tileink_runtime::bevy_tileink::Filter;
    let filter = match mode.as_str() {
        "paths" | "paths_raw" | "paths_rr" => {
            use tileink_runtime::bevy_tileink::Denoiser;
            studio.settings.denoiser = match mode.as_str() {
                "paths_raw" => Denoiser::Off,
                "paths_rr" => Denoiser::Reconstruction,
                _ => Denoiser::Nrd,
            };
            studio.settings.lighting = tileink_runtime::bevy_tileink::LightingMode::Path;
            Some(Filter::Fsr)
        }
        "hybrid" => {
            studio.settings.ray_shadows = true;
            studio.settings.ray_reflections = true;
            studio.settings.ray_gi = true;
            Some(Filter::Fsr)
        }
        "fsr" => Some(Filter::Fsr),
        "dlaa" => Some(Filter::Dlaa),
        "off" => Some(Filter::Off),
        "fsr2" | "dlss" => Some(Filter::Off),
        "ssaa" => Some(Filter::Ssaa2),
        _ => None,
    };
    if let Some(filter) = filter {
        use tileink_runtime::bevy_tileink::SuperResolution;
        studio.settings.upscale = match mode.as_str() {
            "fsr2" => SuperResolution::FsrPerformance,
            "dlss" => SuperResolution::Quality,
            _ => SuperResolution::Off,
        };
        studio.settings.filter = filter;
        studio.game_view.filter = filter;
        studio.game_view.upscale = studio.settings.upscale;
    }
    let mut p = Playback::default();
    assert!(p.play(&studio));
    let ctx = graphics::context()?;
    let dt = Duration::from_nanos(16666667);
    let sprint = mode == "sprint";
    if sprint {
        input(&mut p, KeyCode::ShiftLeft, true);
        input(&mut p, KeyCode::KeyW, true);
        for _ in 0..a
            .next()
            .ok_or("sprint requires the number of fixed ticks")?
            .parse::<usize>()?
        {
            p.advance(dt);
        }
        input(&mut p, KeyCode::KeyW, false);
        input(&mut p, KeyCode::KeyE, true);
        p.advance(dt);
        input(&mut p, KeyCode::KeyE, false);
    } else if mode == "storm" {
        for key in [KeyCode::KeyT, KeyCode::KeyB] {
            input(&mut p, key, true);
        }
        for _ in 0..425 {
            p.advance(dt);
        }
    } else if !mode.is_empty() && !live && filter.is_none() {
        return Err("expected hybrid, paths, paths_raw, paths_rr, fsr, fsr2, dlaa, dlss, off, ssaa, live, sprint, storm or no mode".into());
    }
    // Wait for the streaming workers, without advancing the day or animation.
    // This also makes missing or over-budget layers a hard capture failure.
    use tileink_runtime::editor::partition::CellState;
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut ready = 0;
    loop {
        p.advance(Duration::from_nanos(1));
        let world = p.world().ok_or("no game world")?;
        let mut waiting = false;
        let mut count = 0;
        for id in world.archetypes().iter().flat_map(|a| a.entities()) {
            match world.get::<CellState>(id.id()) {
                Some(CellState::Loading) => waiting = true,
                Some(CellState::Failed(message)) => return Err(message.clone().into()),
                Some(CellState::WaitingForBudget) => return Err("streaming over budget".into()),
                Some(CellState::Resident) => count += 1,
                None => {}
            }
        }
        if waiting {
            ready = 0;
        } else {
            ready += 1;
        }
        if ready >= 12 {
            println!("{count} resident cells");
            break;
        }
        if Instant::now() >= deadline {
            return Err("streaming did not settle".into());
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    println!(
        "{} world poses",
        p.world().unwrap().resource::<RenderFrame>().instances.len()
    );
    let mut raw = std::io::BufWriter::new(std::fs::File::create(format!("{prefix}.raw"))?);
    let mut times = Vec::new();
    let mut peak = 0;
    let mut start = Instant::now();
    for i in 0..126 {
        if i == 20 {
            let _ = p.profiles(true);
            start = Instant::now();
        }
        if i == 110 {
            input(&mut p, KeyCode::KeyW, true);
        }
        if i >= 110 || live {
            p.advance(dt);
        }
        let (tex, stats) = p.draw(&ctx, [1920, 1080])?;
        if (20..110).contains(&i) {
            if let Some(t) = p
                .profiles(true)
                .and_then(|s| s.back())
                .and_then(|s| s.gpu())
            {
                times.push(t.as_secs_f64() * 1000.);
            }
            peak = peak.max(ctx.memory_usage().unwrap().used_bytes);
        }
        if i >= 109 {
            if i == 109 {
                let wall = 90. / start.elapsed().as_secs_f64();
                times.sort_by(f64::total_cmp);
                println!(
                    "{}",
                    serde_json::json!({"wall":wall,"gpu":times.get(times.len()/2),"vram":peak,"samples":times.len(),"scene":stats})
                );
            }
            let v = tex
                .readback()?
                .readback()?
                .pixels
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>();
            if i == 109 {
                std::fs::write(format!("{prefix}.rgba"), v)?;
            } else {
                raw.write_all(&v)?;
            }
        }
    }
    raw.flush()?;
    ctx.check_validation()?;
    Ok(())
}
