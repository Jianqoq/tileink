use super::model::{self, DemoResult};
use peniko::{
    Color, Extend,
    kurbo::{Affine, Circle, Point, Rect},
};
use std::rc::Rc;
use tileink::{scene3d::Renderer3D, *};

const SIZE: [u32; 2] = [960, 640];
const MODEL: ImageKey = ImageKey::new(1);
const WINDOW: Rect = Rect::new(32., 32., 928., 608.);
const PANEL: Rect = Rect::new(64., 473., 408., 574.);

fn card(blur: bool) -> Canvas {
    let mut canvas = Canvas::new(SIZE[0], SIZE[1], 1.);
    let radius = Radius::all(32.);
    canvas.push_rect(
        Rect::new(0., 0., 960., 640.),
        Radius::ZERO,
        Color::from_rgb8(219, 226, 233),
    );
    canvas.push_rect_shadow(
        WINDOW,
        radius,
        ShadowOptions::new(0., 8., 14., 0.5),
        Color::from_rgba8(22, 38, 55, 100),
    );
    canvas.push_clip_sdf_rect_layer(WINDOW, radius);
    canvas.push_rect(WINDOW, Radius::ZERO, Color::from_rgb8(18, 32, 48));
    for x in 0..29 {
        for y in 0..18 {
            canvas.push_circle(
                Circle::new(
                    Point::new(32. + f64::from(x) * 32., 32. + f64::from(y) * 32.),
                    1.,
                ),
                Color::from_rgb8(62, 80, 98),
            );
        }
    }
    canvas.push_rect_shadow(
        Rect::new(373., 506., 587., 526.),
        Radius::all(10.),
        ShadowOptions::new(0., 8., 28., 0.75),
        Color::from_rgba8(0, 0, 0, 180),
    );
    canvas.push_image_key(
        Rect::new(-38., -52., 1018., 652.),
        MODEL,
        Extend::Pad,
        PatternSampling::Bilinear,
    );
    canvas.pop_layer();
    if blur {
        canvas.push_backdrop_layer(
            Filter::Blur {
                std_dev_x: 9.,
                std_dev_y: 9.,
                sampling: BlurSampling::default(),
            },
            Region::rect(PANEL, Radius::all(19.)),
        );
        canvas.pop_layer();
    }
    canvas
}

fn labels(fonts: &mut TextFontSystem, text: &mut TextContext) -> DemoResult<RetainedScene> {
    fonts.db_mut().load_font_file(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/svg/fonts/NotoSans-Regular.ttf"
    ))?;
    let mut c = Canvas::new(SIZE[0], SIZE[1], 1.);
    let mint = Color::from_rgb8(90, 238, 207);
    c.push_rect(PANEL, Radius::all(19.), Color::from_rgba8(62, 88, 113, 157));
    c.push_circle(Circle::new(Point::new(78., 78.), 6.), mint);
    for (x, y, size, color, label) in [
        (96., 64., 17., Color::WHITE, "Tileink   /   Model viewer"),
        (765., 64., 16., mint, "PERSPECTIVE"),
        (88., 488., 23., Color::WHITE, "Instrument cube"),
        (
            88.,
            531.,
            15.,
            Color::from_rgb8(187, 211, 229),
            "24 vertices     /     12 triangles",
        ),
    ] {
        let layout = text.layout(
            fonts,
            TextLayoutOptions::new(label, size)
                .with_attrs(TextAttrs::new().family(TextFamily::Name("Noto Sans"))),
        );
        c.push_text_layout(&layout, Point::new(x, y), color);
    }
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(SIZE[0], SIZE[1], 1., root)?;
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            RetainedNodeId::for_owner(2),
            Rc::new(c),
            Affine::IDENTITY,
        )
        .commit()?;
    Ok(scene)
}

fn plan(context: &NativeContext) -> Result<RenderGraph, NativeError> {
    use GraphResource::{Imported, Persistent, Temporary};
    let pass = |stage, reads, output| GraphPass {
        stage,
        reads,
        output,
    };
    RenderGraph::new(
        context,
        &[
            Imported, Temporary, Temporary, Persistent, Temporary, Imported,
        ],
        vec![
            pass(GraphStage::Graphics, vec![0], 1),
            pass(GraphStage::Canvas, vec![1], 2),
            pass(GraphStage::Canvas, vec![], 3),
            pass(GraphStage::Composite, vec![2, 3], 4),
            pass(GraphStage::Copy, vec![4], 5),
        ],
    )
}
pub(super) fn run() -> DemoResult {
    let blur = !std::env::args().any(|a| a == "--no-blur");
    let mut args = std::env::args().skip_while(|a| a != "--frames");
    let frames = args.nth(1).map_or(Ok(48), |n| n.parse::<u32>())?;
    if frames == 0 {
        return Err("frame count must be positive".into());
    }
    let ctx = model::context()?;
    let mesh = model::cube(&ctx)?;
    let mut fonts = TextFontSystem::new();
    let mut text = TextContext::new();
    let labels = labels(&mut fonts, &mut text)?;
    let mut viewer = Renderer3D::new(&ctx);
    let mut ui = NativeRenderer::with_context(&ctx, SIZE[0], SIZE[1])?;
    let mut compositor = NativeRenderer::with_context(&ctx, SIZE[0], SIZE[1])?;
    let card = card(blur);
    let mut atlas = NativeRenderer::with_context(&ctx, 384, 384)?;
    let material = ctx.create_texture(384, 384)?;
    let upload = atlas.render_retained_to_texture(&model::instrument()?, &material)?;
    let output = ctx.create_texture(SIZE[0], SIZE[1])?;
    let mut recording = if std::env::args().any(|a| a == "--capture") {
        let file = std::io::BufWriter::new(std::fs::File::create("target/turntable.png")?);
        let mut encoder = png::Encoder::new(file, SIZE[0], SIZE[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(frames, 0)?;
        encoder.set_frame_delay(1, 30)?;
        Some(encoder.write_header()?)
    } else {
        None
    };
    let mut graph = plan(&ctx)?;
    for frame in 0..frames {
        let submissions = graph.execute(SIZE, &[&material, &output], |pass| match pass.stage {
            GraphStage::Graphics => {
                let angle = 0.75 + std::f32::consts::TAU * (frame + 1) as f32 / frames as f32;
                let item = model::draw(&mesh, pass.inputs[0], angle);
                viewer
                    .render(pass.output, SIZE, model::camera(), &[item])?
                    .ok_or_else(|| NativeError::Recording("paused view".into()))
            }
            GraphStage::Canvas if !pass.inputs.is_empty() => {
                compositor.bind_texture(MODEL, pass.inputs[0], TextureContent::Tracked)?;
                compositor.render_to_texture(&card, pass.output)
            }
            GraphStage::Canvas => {
                ui.render_retained_with_text_to_texture(&labels, &mut fonts, &mut text, pass.output)
            }
            _ => unreachable!("built-in passes run inside the graph"),
        })?;
        for receipt in submissions {
            receipt.wait()?;
        }
        if frame > 0 && ui.incremental_render_stats().dirty_tiles != 0 {
            return Err("stationary UI was redrawn".into());
        }
        if let Some(writer) = &mut recording {
            writer.write_image_data(&output.readback()?.readback()?.rgba8_bytes())?;
        }
    }
    if let Some(writer) = recording {
        writer.finish()?;
    }
    upload.wait()?;
    let path = if blur {
        "target/model-viewer.png"
    } else {
        "target/model-viewer-sharp.png"
    };
    output.readback()?.readback()?.save(path)?;
    println!("{path}");
    Ok(())
}
