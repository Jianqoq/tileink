//! Present the path tracer's native display target, without viewport readback.
pub(crate) use crate::Result;
use crate::{
    blender::{Cache, Filter, Output, RenderRequest, Session},
    controls::{self, Camera, Input},
    panel::Panel,
    platform::{Size, Window},
    surface,
};
use glam::{Mat4, Vec2, Vec3};
use peniko::kurbo::Rect;
use std::{
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use tileink::{
    Canvas, NativeRenderTarget, NativeRenderer, PatternSampling,
    native_interop::reflex::{Marker, Mode as ReflexMode},
};

const API: &str = if cfg!(feature = "dx12") {
    "dx12"
} else {
    "vulkan"
};

struct Options {
    file: PathBuf,
    size: [u32; 2],
    filter: Option<Filter>,
    max_bounces: Option<u32>,
    trace_percent: Option<u32>,
    queue_ahead: bool,
    reflex: ReflexMode,
    orca: Option<bool>,
    sharc: Option<bool>,
    roulette: Option<bool>,
    smoke: Option<PathBuf>,
}

fn parse_rate(value: &str) -> Result<u32> {
    let percent = value.parse::<u32>()?;
    tileink::scene3d::pbr::RayLightingRate::from_percent(percent)
        .map(tileink::scene3d::pbr::RayLightingRate::percent)
        .ok_or_else(|| "Expected --trace-percent 100, 75, 50 or 25".into())
}

fn dimensions(s: &str) -> Result<[u32; 2]> {
    let (w, h) = s.split_once('x').ok_or("Expected WIDTHxHEIGHT")?;
    let size = [w.parse()?, h.parse()?];
    if size.iter().any(|&n| !(1..=16384).contains(&n)) {
        return Err("Window dimensions must be in 1..=16384".into());
    }
    Ok(size)
}

impl Options {
    fn parse(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Option<Self>> {
        let mut file = None;
        let mut filter = None;
        let mut max_bounces = None;
        let mut trace_percent = None;
        let mut queue_ahead = false;
        let mut reflex = ReflexMode::Off;
        let mut orca = None;
        let mut sharc = None;
        let mut roulette = None;
        let mut size = [1280, 720];
        let mut smoke = None;
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--size") => {
                    size = dimensions(&args.next().ok_or("Missing size")?.to_string_lossy())?;
                }
                Some("--max-bounces") => {
                    let n = args
                        .next()
                        .ok_or("Missing bounce count")?
                        .to_string_lossy()
                        .parse::<u32>()
                        .map_err(|_| "Expected max bounces in 0..=32")?;
                    if n > 32 {
                        return Err("Expected max bounces in 0..=32".into());
                    }
                    max_bounces = Some(n);
                }
                Some("--trace-percent") => {
                    let value = args.next().ok_or("Missing lighting percentage")?;
                    trace_percent = Some(parse_rate(&value.to_string_lossy())?);
                }
                Some("--queue-ahead") => queue_ahead = true,
                Some("--reflex") => reflex = ReflexMode::On,
                Some("--reflex-boost") => reflex = ReflexMode::Boost,
                Some("--no-reflex") => reflex = ReflexMode::Off,
                Some("--orca") => orca = Some(true),
                Some("--no-orca") => orca = Some(false),
                Some("--sharc") => sharc = Some(true),
                Some("--no-sharc") => sharc = Some(false),
                Some("--roulette") => roulette = Some(true),
                Some("--no-roulette") => roulette = Some(false),
                Some("--raw") => filter = Some(Filter::Off),
                Some("--rr") => filter = Some(Filter::RtxptF),
                Some("--smoke") => {
                    smoke = Some(PathBuf::from(
                        args.next().ok_or("Missing capture directory")?,
                    ));
                }
                Some("--help" | "-h") => {
                    println!(
                        "scene_player [scene.json | folder] [--size WIDTHxHEIGHT] [--raw | --rr] [--max-bounces N] [--trace-percent 100|75|50|25] [--roulette | --no-roulette] [--queue-ahead] [--reflex | --reflex-boost | --no-reflex] [--orca | --no-orca] [--sharc | --no-sharc] [--smoke folder]"
                    );
                    return Ok(None);
                }
                Some(s) if s.starts_with('-') => return Err(format!("Unknown option {s}").into()),
                _ if file.is_none() => file = Some(PathBuf::from(arg)),
                _ => return Err("Expected one scene package".into()),
            }
        }
        let Some(mut file) = file.or_else(controls::choose_scene) else {
            return Ok(None);
        };
        if file.is_dir() {
            file.push("scene.json");
        }
        Ok(Some(Self {
            file: file.canonicalize()?,
            size,
            filter,
            max_bounces,
            trace_percent,
            queue_ahead,
            reflex,
            orca,
            sharc,
            roulette,
            smoke,
        }))
    }
}

pub fn run() -> Result {
    let Some(opt) = Options::parse(env::args_os().skip(1))? else {
        return Ok(());
    };
    let dir = opt.file.parent().ok_or("Missing package directory")?;
    let mut frame: RenderRequest = serde_json::from_slice(&fs::read(&opt.file)?)?;
    if let Some(filter) = opt.filter {
        frame.filter = filter;
    }
    if let Some(n) = opt.max_bounces {
        frame.bounces = n;
    }
    if let Some(enabled) = opt.roulette {
        frame.path_roulette = enabled;
    }
    if let Some(enabled) = opt.orca {
        frame.cache = if enabled { Cache::Orca } else { Cache::Off };
    }
    if let Some(enabled) = opt.sharc {
        frame.sharc = enabled;
    }
    if opt.filter == Some(Filter::Off) {
        frame.trace_percent = None;
    }
    if let Some(percent) = opt.trace_percent {
        frame.trace_percent = Some(percent);
    }
    if frame.trace_percent.unwrap_or(100) != 100 && !frame.can_subsample() {
        return Err("Sparse lighting requires --rr, 1 SPP and cache Off".into());
    }
    frame.queue_ahead |= opt.queue_ahead;
    frame.single_frame = false;
    frame.reset = true;
    let mut camera = Camera::new(Mat4::from_cols_array(&frame.view))?;
    let title = format!(
        "Tileink   /   {}   /   {}   /   F12 Settings",
        dir.file_name().unwrap_or_default().to_string_lossy(),
        API.to_uppercase()
    );
    println!("{title}\nLoading {} ...", opt.file.display());
    let window = Window::new(&title, false)?;
    let [width, height] = opt.size;
    window.request_inner_size(Size { width, height })?;
    let mut host = surface::create(API, &window, opt.size, false)?;
    let mut renderer = NativeRenderer::with_context(host.context(), width, height)?;
    // The host composite shares the queue, but is never part of a scene
    // submission. Turn timestamps on for the 3D context only.
    let mut scene = host.context().clone();
    let timing = scene.capabilities().gpu_timestamps;
    scene.set_gpu_timing(timing)?;
    let mut session = Session::new(&scene);
    let mut panel = Panel::new(opt.reflex, scene.supports_dlss_ray_reconstruction());
    panel.stats.reset();
    let mut input = Input::default();
    let mut events = Vec::new();
    let mut last = Instant::now();
    let mut count = 0;
    if let Some(path) = &opt.smoke {
        fs::create_dir_all(path)?;
    }
    while window.pump_with(|message| events.extend(controls::event(message))) {
        let Size { width, height } = window.inner_size()?;
        if width == 0 || height == 0 {
            events.clear();
            panel.stats.reset();
            input.release();
            std::thread::sleep(Duration::from_millis(40));
            last = Instant::now();
            continue;
        }
        if frame.size != [width, height] {
            frame.size = [width, height];
            panel.stats.reset();
        }
        if opt.smoke.is_some() {
            events.extend(panel.smoke_event(count));
        }
        let pointer = controls::pointer(&window)?;
        let commands = panel.input(&mut frame, pointer, events.iter().copied());
        events.clear();
        if let Err(e) = host.begin_reflex(frame.size, panel.reflex) {
            eprintln!("Reflex disabled ({e})");
            panel.reflex = ReflexMode::Off;
            panel.reflex_unavailable = true;
            host.begin_reflex(frame.size, panel.reflex)?;
        }
        if let Some(r) = host.reflex() {
            r.mark(Marker::SimulationStart)?;
            r.mark(Marker::Input)?;
        }
        let now = Instant::now();
        let Some(motion) = input.poll(
            &window,
            now.duration_since(last).as_secs_f32(),
            panel.contains(pointer),
        )?
        else {
            break;
        };
        last = now;
        if commands.home {
            frame.view = camera.reset()?.to_cols_array();
            frame.reset = true;
        } else if motion.movement != Vec3::ZERO || motion.mouse != Vec2::ZERO {
            frame.view = camera
                .advance(motion.movement, motion.mouse)
                .to_cols_array();
        }
        if opt.smoke.is_some() && count == 8 {
            frame.view = camera
                .advance(Vec3::new(0.8, 2.4, 0.), Vec2::ZERO)
                .to_cols_array();
            frame.reset = true;
        }
        if let Some(r) = host.reflex() {
            r.mark(Marker::SimulationEnd)?;
            r.mark(Marker::RenderStart)?;
        }
        session.draw(
            &scene,
            dir,
            &mut frame,
            Output {
                profile: timing,
                viewport: true,
            },
        )?;
        let image = session
            .target
            .as_ref()
            .ok_or("Missing ray display texture")?
            .clone();
        if commands.save {
            let name = format!(
                "tileink-{}.png",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis()
            );
            image.readback()?.readback()?.save(&name)?;
            println!("Saved {name}");
        }
        if let Some(folder) = &opt.smoke
            && matches!(count, 7 | 15)
        {
            let path = folder.join(format!("{API}-{count}.png"));
            image.readback()?.readback()?.save(path)?;
        }
        let mut canvas = Canvas::new(width, height, 1.);
        canvas
            .push_viewport(
                Rect::new(0., 0., width.into(), height.into()),
                (width, height),
                PatternSampling::Bilinear,
                move |_| Ok(image.clone()),
            )
            .ok_or("Invalid viewport")?;
        panel.paint(&mut canvas, &frame, API, pointer);
        let target = host.acquire(frame.size)?;
        let output = if host.preserves_target() {
            NativeRenderTarget::from(&target)
        } else {
            NativeRenderTarget::transient(&target)
        };
        let usage = host.target_use(output)?;
        let submission = renderer.render_with_text_to_target_use(
            &canvas,
            &mut panel.fonts,
            &mut panel.text,
            usage,
        )?;
        host.present(submission)?;
        panel.stats.presented(session.viewport_gpu, Instant::now());
        if let Some(folder) = &opt.smoke
            && matches!(count, 11 | 15)
        {
            let composed = host.context().create_texture(width, height)?;
            renderer
                .render_with_text_to_texture(&canvas, &mut panel.fonts, &mut panel.text, &composed)?
                .wait()?;
            let capture = composed.readback()?.readback()?;
            let page = if count == 11 { "timing" } else { "hud" };
            capture.save(folder.join(format!("{API}-{page}.png")))?;
            panel.verify_smoke(count, timing)?;
            println!(
                "{page} | 3D GPU: {:?} ms | last completed: {:?}",
                panel.stats.gpu_ms(),
                session.viewport_gpu
            );
        }
        host.context().check_validation()?;
        if count == 0 {
            if opt.smoke.is_none() {
                controls::show(&window)?;
            }
            println!("Presented {width} x {height}");
            last = Instant::now();
        }
        count += 1;
        if opt.smoke.is_some() && count == 16 {
            break;
        }
    }
    session.finish()?;
    host.finish()?;
    if opt.smoke.is_some() && count != 16 {
        return Err("Presentation stopped before verification finished".into());
    }
    println!(
        "{API} presented {count} frames, Reflex {:?}, ORCA {}, SHaRC {}",
        panel.reflex,
        frame.cache == Cache::Orca,
        frame.sharc
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn player_reflex_and_cache_flags_are_independent() -> Result {
        let parse = |flags: &str| {
            Options::parse(
                std::iter::once(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
                    .chain(flags.split_whitespace())
                    .map(std::ffi::OsString::from),
            )
            .map(Option::unwrap)
        };
        let defaults = parse("")?;
        assert_eq!(
            (defaults.reflex, defaults.orca, defaults.sharc),
            (ReflexMode::Off, None, None)
        );
        for (flags, expected) in [
            ("--reflex --sharc", (ReflexMode::On, None, Some(true))),
            (
                "--reflex-boost --orca --sharc",
                (ReflexMode::Boost, Some(true), Some(true)),
            ),
            (
                "--sharc --no-sharc --orca",
                (ReflexMode::Off, Some(true), Some(false)),
            ),
            (
                "--reflex --no-orca --sharc --no-reflex",
                (ReflexMode::Off, Some(false), Some(true)),
            ),
        ] {
            let o = parse(flags)?;
            assert_eq!((o.reflex, o.orca, o.sharc), expected);
        }
        Ok(())
    }
    #[test]
    fn player_parses_lighting_rate() -> Result {
        for rate in [100, 75, 50, 25] {
            assert_eq!(parse_rate(&rate.to_string())?, rate);
        }
        for value in ["", "50%", "-25", "0", "51", "101", "4294967296"] {
            assert!(parse_rate(value).is_err());
        }
        Ok(())
    }

    #[test]
    fn player_rejects_invalid_sizes() -> Result {
        assert_eq!(dimensions("1920x1080")?, [1920, 1080]);
        for value in ["0x2", "12", "1x16385", "1x-1"] {
            assert!(dimensions(value).is_err());
        }
        Ok(())
    }
}
