//! Capture an alternating A/B run of the same scrolling chart into a local HTML file.
use peniko::{
    Color,
    kurbo::{Affine, Rect},
};
use serde_json::{Value, json};
use std::{
    error::Error,
    hint::black_box,
    rc::Rc,
    time::{Duration, Instant},
};
use tileink::{
    CandleStick, Canvas, FrameProfile, NativeBackend, NativeContext, NativeContextOptions,
    NativeRenderer, Radius, RetainedNodeId, RetainedParent, RetainedScene,
};
// Shader-only builds have no submission clock or device.
#[cfg(tileink_native_runtime)]
mod baseline;

const SIZE: (u32, u32) = (1920, 1080);
const WARM_UP: usize = 12;
const FRAMES: usize = 96;

struct Chart {
    depth: [Vec<Rect>; 8],
    bars: [Vec<CandleStick>; 2],
}

impl Chart {
    fn new() -> Self {
        let mut depth: [Vec<_>; 8] = std::array::from_fn(|_| Vec::new());
        let mut bars: [Vec<_>; 2] = std::array::from_fn(|_| Vec::new());
        for col in 0..320_usize {
            let x = col as f64 * 8.;
            let mid = 490. + (col as f64 / 17.).sin() * 175. + (col as f64 / 5.).cos() * 68.;
            for row in 0..40 {
                let y = f64::from(row) * 27.;
                let level = ((row as usize * 173 + col * 107) ^ (row as usize * col)) % depth.len();
                depth[level].push(Rect::new(x, y, x + 7.75, y + 26.5));
            }
            let h = 12. + (col * 47 % 76) as f32;
            let mid = mid as f32;
            bars[usize::from(col % 5 < 2)].push(CandleStick::new(
                x as f32 + 4.,
                mid - 41.,
                mid + h + 30.,
                mid,
                mid + h,
                5,
                1,
            ));
        }
        Self { depth, bars }
    }

    fn record(&self, canvas: &mut Canvas, batched: bool) {
        for (i, rects) in self.depth.iter().enumerate() {
            let color = Color::from_rgb8(14, 25 + i as u8 * 5, 43 + i as u8 * 8);
            if batched {
                canvas.push_rects(rects, Radius::ZERO, color);
            } else {
                for &rect in rects {
                    canvas.push_rect(rect, Radius::ZERO, color);
                }
            }
        }
        for (bars, color) in self.bars.iter().zip([
            Color::from_rgb8(63, 229, 181),
            Color::from_rgb8(255, 131, 108),
        ]) {
            if batched {
                canvas.push_candlesticks(bars, color);
            } else {
                for &bar in bars {
                    canvas.push_candlestick(bar, color);
                }
            }
        }
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

fn profile(p: &FrameProfile, wall: f64) -> Value {
    let s = &p.stats;
    json!({"wall":wall,"phases":[ms(p.materialization),ms(p.preparation),ms(p.encoding),ms(p.submission)],
        "tiles":s.total_tiles,"dirty":s.dirty_tiles,"changed":s.changed_tiles,
        "upload":s.gpu_uploaded_bytes,"batches":s.draw_batches,
        "reason":s.full_redraw_reason.map(|why|format!("{why:?}")),
        "copy":s.scroll_reuse.map(|region|[region.destination,region.extent])})
}

fn summary(label: &str, samples: &[f64]) {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    println!(
        "{label}   p50 {:.4} ms   p95 {:.4} ms",
        sorted[sorted.len().div_ceil(2) - 1],
        sorted[(sorted.len() * 95).div_ceil(100) - 1]
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    let backend = if cfg!(feature = "metal") {
        NativeBackend::Metal
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Dx12
    };
    let context = NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            ..Default::default()
        },
    )?;
    let chart = Chart::new();
    #[cfg(tileink_native_runtime)]
    if std::env::args().nth(1).as_deref() == Some("--baseline") {
        return baseline::run(&context, &chart);
    }
    let mut canvases = std::array::from_fn::<_, 2, _>(|_| Canvas::new(SIZE.0, SIZE.1, 1.));
    let mut recording = [Vec::new(), Vec::new()];
    for i in 0..WARM_UP + FRAMES {
        for j in [i % 2, 1 - i % 2] {
            canvases[j].reset();
            let start = Instant::now();
            chart.record(black_box(&mut canvases[j]), j == 1);
            let elapsed = ms(start.elapsed());
            if i >= WARM_UP {
                recording[j].push(elapsed);
            }
        }
    }
    summary("Canvas scalar", &recording[0]);
    summary("Canvas batch ", &recording[1]);
    let [scalar, batched] = canvases;
    let draws = batched.draw_count();
    let mut renderers = vec![
        NativeRenderer::with_context(&context, SIZE.0, SIZE.1)?,
        NativeRenderer::with_context(&context, SIZE.0, SIZE.1)?,
    ];
    let a = renderers[0].render_to_image(&scalar)?.readback()?;
    let b = renderers[1].render_to_image(&batched)?.readback()?;
    if a.pixels != b.pixels {
        return Err("scalar and batch pixels differ".into());
    }
    let root = RetainedNodeId::for_owner(1);
    let node = RetainedNodeId::for_owner(2);
    let mut scene = RetainedScene::new(SIZE.0, SIZE.1, 1., root)?;
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            node,
            Rc::new(batched),
            Affine::IDENTITY,
        )
        .commit()?;
    renderers[1].set_scroll_reuse(true);
    for renderer in &mut renderers {
        renderer.set_profile_capacity(FRAMES);
    }
    let mut timings = [Vec::new(), Vec::new()];
    for i in 0..WARM_UP + FRAMES {
        scene
            .transaction()
            .set_transform(node, Affine::translate((-(i as f64) * 4., 0.)))
            .commit()?;
        for j in [i % 2, 1 - i % 2] {
            let start = Instant::now();
            renderers[j].render_retained(&scene)?.wait()?;
            let elapsed = ms(start.elapsed());
            if i >= WARM_UP {
                timings[j].push(elapsed);
            }
        }
    }
    summary("Auto redraw  ", &timings[0]);
    summary("Scroll reuse ", &timings[1]);
    let series: Vec<Vec<_>> = renderers
        .iter()
        .zip(timings)
        .map(|(renderer, times)| {
            renderer
                .frame_profiles()
                .iter()
                .zip(times)
                .map(|(p, t)| profile(p, t))
                .collect()
        })
        .collect();
    if renderers[1]
        .frame_profiles()
        .iter()
        .any(|p| p.stats.scroll_reuse.is_none())
    {
        return Err("expected every measured translation to reuse pixels".into());
    }
    let a = renderers[0].render_retained_to_image(&scene)?.readback()?;
    let b = renderers[1].render_retained_to_image(&scene)?.readback()?;
    if a.pixels != b.pixels {
        return Err("final scroll pixels differ".into());
    }
    let data = json!({"backend":format!("{backend:?}"),"size":SIZE,"draws":draws,"record":recording,"series":series});
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "frame-inspector.html".into());
    std::fs::write(
        &path,
        include_str!("report.html").replace("__DATA__", &data.to_string()),
    )?;
    println!("{path}");
    Ok(())
}
