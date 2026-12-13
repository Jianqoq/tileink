//! Fixed chart workload for comparing renderer changes. Keep layout/edits outside
//! the submission timer. Waiting serializes samples, it does not measure GPU time.
use super::*;
use peniko::kurbo::Point;
use tileink::{
    Filter, Region, TextAttrs, TextContext, TextFamily, TextFontSystem, TextLayoutOptions,
};

fn percentiles(mut samples: Vec<f64>) -> Value {
    samples.sort_unstable_by(f64::total_cmp);
    json!([
        samples[samples.len().div_ceil(2) - 1],
        samples[(samples.len() * 95).div_ceil(100) - 1]
    ])
}

pub(super) fn run(context: &NativeContext, chart: &Chart) -> Result<(), Box<dyn Error>> {
    let mut fonts = TextFontSystem::new();
    fonts.db_mut().load_font_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/svg/fonts/NotoSans-Regular.ttf"
    ))?;
    let mut text = TextContext::new();
    let mut base = Canvas::new(SIZE.0, SIZE.1, 1.);
    chart.record(&mut base, true);
    let base = Rc::new(base);
    let root = RetainedNodeId::for_owner(1);
    let plot = RetainedNodeId::for_owner(2);
    let overlay = RetainedNodeId::for_owner(3);
    let mut measured = context.clone();
    let timing = std::env::args().any(|a| a == "--gpu");
    measured.set_gpu_timing(timing)?;
    let mut results = json!({
        "backend": format!("{:?}", context.backend()),
        "size": SIZE, "warmup": WARM_UP, "samples": FRAMES,
        "timestamps": timing, "memory_sample": "after_submit_before_wait"
    });
    for case in ["static", "scroll", "edit", "backdrop"] {
        let mut renderer = NativeRenderer::with_context(&measured, SIZE.0, SIZE.1)?;
        renderer.set_profile_capacity(FRAMES);
        let mut scene = RetainedScene::new(SIZE.0, SIZE.1, 1., root)?;
        scene
            .transaction()
            .insert_scene(
                RetainedParent::content(root),
                None,
                plot,
                Rc::clone(&base),
                Affine::IDENTITY,
            )
            .commit()?;
        let mut cpu = Vec::new();
        let mut gpu = Vec::new();
        let mut peak_bytes = None;
        let mut cold_gpu = None;
        let mut cold = 0.;
        for i in 0..=WARM_UP + FRAMES {
            if matches!(case, "scroll" | "backdrop") {
                scene
                    .transaction()
                    .set_transform(plot, Affine::translate((-(i as f64) * 4., 0.)))
                    .commit()?;
            }
            if i == 0 || case == "edit" {
                let mut label = Canvas::new(SIZE.0, SIZE.1, 1.);
                let area = Rect::new(24., 24., 344., 128.);
                if case == "backdrop" {
                    label.push_backdrop_layer(
                        Filter::Blur {
                            std_dev_x: 8.,
                            std_dev_y: 8.,
                            sampling: tileink::BlurSampling::default(),
                        },
                        Region::rect(area, Radius::all(12.)),
                    );
                    label.pop_layer();
                }
                label.push_rect(area, Radius::all(12.), Color::from_rgba8(18, 32, 44, 154));
                let price = format!("Close   {:.2}", 168.25 + i as f64 * 0.01);
                let layout = text.layout(
                    &mut fonts,
                    TextLayoutOptions::new(&price, 24.)
                        .with_attrs(TextAttrs::new().family(TextFamily::Name("Noto Sans"))),
                );
                label.push_text_layout(&layout, Point::new(48., 56.), Color::WHITE);
                let mut tx = scene.transaction();
                if i == 0 {
                    tx.insert_scene(
                        RetainedParent::content(root),
                        None,
                        overlay,
                        Rc::new(label),
                        Affine::IDENTITY,
                    );
                } else {
                    tx.replace_scene(overlay, Rc::new(label));
                }
                tx.commit()?;
            }
            let start = Instant::now();
            let receipt = renderer.render_retained_with_text(&scene, &mut fonts, &mut text)?;
            let elapsed = ms(start.elapsed());
            peak_bytes = peak_bytes.max(context.memory_usage().map(|m| m.used_bytes));
            let interval = receipt.wait_with_gpu_time()?.map(ms);
            if i == 0 {
                cold = elapsed;
                cold_gpu = interval;
            }
            if i > WARM_UP {
                cpu.push(elapsed);
                gpu.extend(interval);
            }
        }
        let profiles = renderer.frame_profiles();
        // Separate renderer phases so a driver submission cost can be
        // distinguished from layout, invalidation or command encoding.
        let phase = |field: fn(&FrameProfile) -> Duration| {
            percentiles(profiles.iter().map(|p| ms(field(p))).collect())
        };
        results[case] = json!({
            "peak_bytes": peak_bytes, "cold_cpu_ms": cold, "cpu_ms": percentiles(cpu),
            "materialization_ms": phase(|p| p.materialization),
            "preparation_ms": phase(|p| p.preparation),
            "encoding_ms": phase(|p| p.encoding),
            "submission_ms": phase(|p| p.submission),
            "cold_gpu_ms": cold_gpu, "timed_submissions": gpu.len(),
            "gpu_ms": (!gpu.is_empty()).then(|| percentiles(gpu)),
            "dirty_tiles": percentiles(profiles.iter().map(|p| f64::from(p.stats.dirty_tiles)).collect()),
            "upload_bytes": percentiles(profiles.iter().map(|p| p.stats.gpu_uploaded_bytes as f64).collect())
        });
    }
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
