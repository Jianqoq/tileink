//! Present the path tracer's native display target, without viewport readback.
pub(crate) use crate::Result;
use crate::{
    blender::{Filter, Output, RenderRequest, Session},
    controls::{self, Camera, Input},
    platform::{Size, Window},
    surface,
};
use glam::{Mat4, Vec2, Vec3};
use peniko::{
    Color,
    kurbo::{Point, Rect},
};
use std::{
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use tileink::{
    Canvas, NativeRenderTarget, NativeRenderer, PatternSampling, Radius, TextAttrs, TextContext,
    TextFamily, TextFontSystem, TextLayoutOptions,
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
    fn parse() -> Result<Option<Self>> {
        let mut args = env::args_os().skip(1);
        let mut file = None;
        let mut filter = None;
        let mut max_bounces = None;
        let mut trace_percent = None;
        let mut queue_ahead = false;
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
                        "scene_player [scene.json | folder] [--size WIDTHxHEIGHT] [--raw | --rr] [--max-bounces N] [--trace-percent 100|75|50|25] [--roulette | --no-roulette] [--queue-ahead] [--smoke folder]"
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
            roulette,
            smoke,
        }))
    }
}

struct Overlay {
    fonts: TextFontSystem,
    text: TextContext,
    label: String,
    start: Instant,
    frames: u32,
}

impl Overlay {
    fn new() -> Self {
        let mut fonts = TextFontSystem::new();
        fonts
            .db_mut()
            .load_font_data(include_bytes!("../../src/svg/fonts/NotoSans-Regular.ttf").to_vec());
        Self {
            fonts,
            text: TextContext::new(),
            label: "Starting".into(),
            start: Instant::now(),
            frames: 0,
        }
    }

    fn presented(&mut self) {
        let seconds = self.start.elapsed().as_secs_f64();
        self.frames += 1;
        if seconds >= 0.5 || (self.label == "Starting" && self.frames == 5) {
            let fps = f64::from(self.frames) / seconds;
            self.label = format!("{fps:.1} FPS    /    {:.1} ms", 1000.0 / fps);
            self.start = Instant::now();
            self.frames = 0;
        }
    }

    fn line(&mut self, canvas: &mut Canvas, x: f64, y: f64, text: &str, color: Color) {
        let layout = self.text.layout(
            &mut self.fonts,
            TextLayoutOptions::new(text, 14.)
                .with_attrs(TextAttrs::new().family(TextFamily::Name("Noto Sans"))),
        );
        canvas.push_text_layout(&layout, Point::new(x, y), color);
    }

    fn paint(&mut self, canvas: &mut Canvas, frame: &RenderRequest) {
        let [w, h] = frame.size;
        let dark = Color::from_rgba8(9, 16, 22, 218);
        let filter = match frame.filter {
            Filter::RtxptF => "RR F",
            Filter::Rtxpt => "RR",
            Filter::Off => "RAW",
        };
        let config = format!(
            "{}    {} x {}    {}    {} SPP    {} bounces    {}% lit",
            API.to_uppercase(),
            w,
            h,
            filter,
            frame.samples,
            frame.bounces,
            frame.trace_percent.unwrap_or(100)
        );
        canvas.push_rect(Rect::new(18., 18., 454., 81.), Radius::all(9.), dark);
        self.line(canvas, 32., 26., "TILEINK", Color::from_rgb8(116, 235, 204));
        self.line(canvas, 108., 26., &self.label.clone(), Color::WHITE);
        self.line(canvas, 32., 51., &config, Color::from_rgb8(206, 219, 230));
        if h > 176 && w > 725 {
            let y = f64::from(h) - 55.;
            canvas.push_rect(Rect::new(18., y, 713., y + 37.), Radius::all(8.), dark);
            self.line(
                canvas, 32., y + 8.,
                "WASD  Move     RMB  Look     Q / E  Height     Shift  Fast     Home  Reset     F1  HUD     F12  Save     Esc  Exit",
                Color::WHITE,
            );
        }
    }
}

pub fn run() -> Result {
    let Some(opt) = Options::parse()? else {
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
        "Tileink   /   {}   /   {}",
        dir.file_name().unwrap_or_default().to_string_lossy(),
        API.to_uppercase()
    );
    println!("{title}\nLoading {} ...", opt.file.display());
    let window = Window::new(&title, false)?;
    let [width, height] = opt.size;
    window.request_inner_size(Size { width, height })?;
    let mut host = surface::create(API, &window, opt.size, false)?;
    let mut renderer = NativeRenderer::with_context(host.context(), width, height)?;
    let mut session = Session::new(host.context());
    let mut overlay = Overlay::new();
    let mut input = Input::default();
    let mut hud = true;
    let mut last = Instant::now();
    let mut count = 0;
    if let Some(path) = &opt.smoke {
        fs::create_dir_all(path)?;
    }
    while window.pump() {
        let Size { width, height } = window.inner_size()?;
        if width == 0 || height == 0 {
            input.release();
            std::thread::sleep(Duration::from_millis(40));
            last = Instant::now();
            continue;
        }
        frame.size = [width, height];
        let now = Instant::now();
        let Some(motion) = input.poll(&window, now.duration_since(last).as_secs_f32())? else {
            break;
        };
        last = now;
        let [home, toggle, save, rate] = motion.actions;
        if rate && frame.can_subsample() {
            frame.trace_percent = Some(match frame.trace_percent.unwrap_or(100) {
                100 => 75,
                75 => 50,
                50 => 25,
                _ => 100,
            });
            frame.reset = true;
        }
        hud ^= toggle;
        if home {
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
        session.draw(
            host.context(),
            dir,
            &mut frame,
            Output {
                profile: false,
                viewport: true,
            },
        )?;
        let image = session
            .target
            .as_ref()
            .ok_or("Missing ray display texture")?
            .clone();
        if save {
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
        if hud {
            overlay.paint(&mut canvas, &frame);
        }
        let target = host.acquire(frame.size)?;
        let output = if host.preserves_target() {
            NativeRenderTarget::from(&target)
        } else {
            NativeRenderTarget::transient(&target)
        };
        let usage = host.target_use(output)?;
        let submission = renderer.render_with_text_to_target_use(
            &canvas,
            &mut overlay.fonts,
            &mut overlay.text,
            usage,
        )?;
        host.present(submission)?;
        if let Some(folder) = &opt.smoke
            && count == 15
        {
            // Exercise the same viewport composite and HUD as the window.
            let composed = host.context().create_texture(width, height)?;
            renderer
                .render_with_text_to_texture(
                    &canvas,
                    &mut overlay.fonts,
                    &mut overlay.text,
                    &composed,
                )?
                .wait()?;
            let capture = composed.readback()?.readback()?;
            capture.save(folder.join(format!("{API}-hud.png")))?;
            // The dark panel alone cannot produce a bright, white FPS label.
            if width >= 391
                && height >= 81
                && !capture
                    .pixels
                    .chunks_exact(width as usize)
                    .take(51)
                    .skip(26)
                    .any(|row| {
                        row[108..380]
                            .iter()
                            .any(|p| p.to_le_bytes()[..3].iter().all(|&ch| ch > 180))
                    })
            {
                return Err("Missing FPS text in the composited frame".into());
            }
        }
        host.context().check_validation()?;
        if count == 0 {
            if opt.smoke.is_none() {
                controls::show(&window)?;
            }
            println!("Presented {width} x {height}");
            overlay.start = Instant::now();
            last = Instant::now();
        } else {
            overlay.presented();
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
    println!("{API} presented {count} frames");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
