//! Render the same saved scene at presentation resolution without Studio chrome.
//! Arguments: scene or model, PNG path, optional width and height, then optional
//! orbit override (target x y z, yaw, pitch, distance, light azimuth).
//! TILEINK_STUDY reads a JSON camera and lighting preset. TILEINK_SCENE
//! optionally saves it with the model for interactive Game view inspection.
//! TILEINK_STEP advances the ocean by a fixed number of seconds per frame.
//! TILEINK_ORBIT_STEP rotates the camera in radians per frame for motion tests.
//! TILEINK_BAKE selects a 2–8 probe grid for a four-bounce GPU bake before
//! saving the scene. The saved scene no longer needs a live probe update.
//! TILEINK_PATH_SAMPLES selects offline camera paths. TILEINK_PATH_DEPTH
//! controls the surface budget. Use .exr to retain linear radiance.
use std::{env, error::Error, path::PathBuf};
use tileink_runtime::editor::Loaded;
#[path = "../../tests/support/graphics.rs"]
mod graphics;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let input = PathBuf::from(args.next().ok_or("expected a scene or model")?);
    let png = PathBuf::from(args.next().ok_or("expected a PNG path")?);
    let mut studio = Loaded::open(&input)?.activate();
    let mut args = args.map(|v| v.into_string().map_err(|_| "invalid number"));
    let width = args
        .next()
        .transpose()?
        .map_or(Ok(1920), |v| v.parse::<u32>())?;
    let height = args
        .next()
        .transpose()?
        .map_or(Ok(1080), |v| v.parse::<u32>())?;
    studio.prepare_view([width, height]);
    if let Some(file) = env::var_os("TILEINK_STUDY") {
        let preset: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
        studio.camera = serde_json::from_value(preset["camera"].clone())?;
        let mut defaults = serde_json::to_value(studio.settings)?;
        for (field, value) in preset["lighting"].as_object().ok_or("missing lighting")? {
            *defaults.get_mut(field).ok_or("unknown lighting field")? = value.clone();
        }
        studio.settings = serde_json::from_value(defaults)?;
    } else if let Some(saved) = studio.game_view.camera {
        studio.camera = saved;
        studio.settings = studio.game_settings();
    }
    let pose = args
        .map(|v| Ok(v?.parse::<f32>()?))
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    match *pose.as_slice() {
        [x, y, z, yaw, pitch, distance, azimuth] => {
            studio.camera.center = glam::vec3(x, y, z);
            studio.camera.yaw = yaw;
            studio.camera.pitch = pitch;
            studio.camera.distance = distance;
            studio.settings.direction = azimuth;
            studio.settings.cascades = true;
        }
        [] => {}
        _ => return Err("expected seven camera and light parameters".into()),
    }
    let ctx = graphics::context()?;
    if let Ok(value) = env::var("TILEINK_PATH_SAMPLES") {
        let samples = value.parse::<u32>()?;
        let bounces = env::var("TILEINK_PATH_DEPTH").map_or(Ok(6), |s| s.parse::<u32>())?;
        let start = std::time::Instant::now();
        let image = studio
            .prepare_bake()
            .trace_on(&ctx, [width, height], samples, bounces)?;
        ctx.check_validation()?;
        tileink_viewer::offline::save(&png, [width, height], &image, studio.settings.exposure)?;
        println!(
            "{} · hardware {} · {samples} spp · {bounces} hits · {:?}",
            ctx.backend(),
            ctx.supports_ray_queries(),
            start.elapsed()
        );
        return Ok(());
    }
    if let Ok(value) = env::var("TILEINK_BAKE") {
        let side = value.parse::<u32>()?;
        let start = std::time::Instant::now();
        studio.settings.dynamic_gi = false;
        let capture = studio.prepare_bake().integrate_on(&ctx, side, 4)?;
        studio.commit_bake(capture)?;
        println!(
            "GPU bake, {side} probes per axis including preparation and readback · {:?}",
            start.elapsed()
        );
    }
    if let Some(scene) = env::var_os("TILEINK_SCENE") {
        studio.game_view.camera = Some(studio.camera);
        studio.game_view.effects = studio.settings.effects;
        studio.game_view.filter = studio.settings.filter;
        studio.game_view.sampling = studio.settings.sampling;
        studio.save_scene(PathBuf::from(scene))?;
    }
    let tick = env::var("TILEINK_STEP").map_or(Ok(0.0), |v| v.parse::<f32>())?;
    let start = studio.settings.ocean.time;
    let yaw = studio.camera.yaw;
    let orbit = env::var("TILEINK_ORBIT_STEP").map_or(Ok(0.0), |v| v.parse::<f32>())?;
    let mut times = Vec::new();
    for i in 0..24 {
        studio.settings.ocean.time = start + i as f32 * tick;
        studio.camera.yaw = yaw + i as f32 * orbit;
        let frame = studio.render(&ctx, [width, height])?;
        let (ms, bytes) = studio.finish_frame()?;
        if let Some(profile) = studio.profile(false) {
            for pass in &profile.passes {
                if pass.label == "GPU irradiance probes" {
                    println!("Probe sweep {} · {:?}", i + 1, pass.gpu);
                }
            }
        }
        if i >= 8
            && let Some(t) = ms
        {
            times.push(t);
        }
        if i == 23 {
            let pixels = frame.readback()?.readback()?.pixels;
            image::save_buffer(
                &png,
                bytemuck::cast_slice(&pixels),
                width,
                height,
                image::ColorType::Rgba8,
            )?;
            times.sort_by(f64::total_cmp);
            if let Some(frame) = studio.profile(false) {
                for pass in &frame.passes {
                    println!("{} · {} draws · {:?}", pass.label, pass.draws, pass.gpu);
                }
            }
            println!(
                "{} | {} x {} | GPU median {:?} ms | {} bytes | {}",
                input.display(),
                width,
                height,
                times.get(times.len() / 2),
                bytes,
                studio.stats
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}
