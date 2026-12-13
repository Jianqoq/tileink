use super::platform::{Size, Window};
use super::surface::Host;
pub use super::surface::Result;
use peniko::Color;
use peniko::kurbo::{Affine, Rect};
use std::rc::Rc;
use tileink::{
    Canvas, NativeRenderTarget, NativeRenderer, Radius, RetainedNodeId, RetainedParent,
    RetainedScene,
};
struct State {
    // Renderer resources and imported images must be released before the host window.
    renderer: NativeRenderer,
    host: Box<dyn Host>,
    scene: RetainedScene,
    size: [u32; 2],
    window: Window,
}
struct App {
    state: State,
    backend: String,
    smoke: bool,
    frames: u32,
    sizes: Vec<[u32; 2]>,
}
fn scene(size: [u32; 2]) -> Result<RetainedScene> {
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(size[0], size[1], 1.0, root)?;
    let mut canvas = Canvas::new(size[0], size[1], 1.0);
    canvas.push_rect(
        Rect::new(0.0, 0.0, f64::from(size[0]), f64::from(size[1])),
        Radius::ZERO,
        Color::from_rgba8(18, 25, 39, 255),
    );
    canvas.push_rect(
        Rect::new(24.0, 24.0, 160.0, 90.0),
        Radius::ZERO,
        Color::from_rgba8(41, 173, 151, 255),
    );
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            RetainedNodeId::for_owner(2),
            Rc::new(canvas),
            Affine::IDENTITY,
        )
        .commit()?;
    Ok(scene)
}
impl App {
    fn new(backend: String, smoke: bool) -> Result<Self> {
        let window = Window::new(&format!("Tileink native {backend}"), !smoke)?;
        let size = window.inner_size()?;
        let size = [size.width, size.height];
        let host = super::surface::create(&backend, &window, size, true)?;
        let renderer = NativeRenderer::with_context(host.context(), size[0], size[1])?;
        // Construction owns the complete initialized state; the event loop
        // never needs an absent-state path or deferred initialization checks.
        Ok(Self {
            state: State {
                renderer,
                host,
                scene: scene(size)?,
                size,
                window,
            },
            backend,
            smoke,
            frames: 0,
            sizes: Vec::new(),
        })
    }
    fn draw(&mut self) -> Result {
        let state = &mut self.state;
        let extent = state.window.inner_size()?;
        let size = [extent.width, extent.height];
        // Minimized surfaces have no acquirable image; keep retained state intact.
        if size.contains(&0) {
            return Ok(());
        }
        if state.size != size {
            state.scene = scene(size)?;
            state.size = size;
        }
        let target = state.host.acquire(size)?;
        let target = if state.host.preserves_target() {
            NativeRenderTarget::from(&target)
        } else {
            NativeRenderTarget::transient(&target)
        };
        let usage = state.host.target_use(target)?;
        let submission = state
            .renderer
            .render_retained_to_target_use(&state.scene, usage)?;
        state.host.present(submission)?;
        state.host.context().check_validation()?;
        self.frames += 1;
        if self.sizes.last() != Some(&size) {
            self.sizes.push(size);
        }
        if self.smoke && self.frames == 3 {
            state.window.request_inner_size(Size {
                width: 480,
                height: 270,
            })?;
        }
        Ok(())
    }
}
pub fn run() -> Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let backend = args.first().cloned().unwrap_or_else(|| {
        if cfg!(feature = "metal") {
            "metal".into()
        } else if cfg!(feature = "dx12") {
            "dx12".into()
        } else {
            "vulkan".into()
        }
    });
    let mut app = App::new(backend, args.iter().any(|s| s == "--smoke"))?;
    loop {
        let visible = app.state.window.pump();
        if !app.smoke && !visible {
            break;
        }
        app.draw()?;
        if app.smoke && app.frames >= 8 {
            break;
        }
    }
    app.state.host.finish()?;
    if app.smoke && (app.frames != 8 || app.sizes.len() < 2) {
        return Err(format!(
            "smoke did not complete eight frames and a real resize: {:?}",
            app.sizes
        )
        .into());
    }
    println!(
        "{}: {} native present frames completed; physical sizes {:?}",
        app.backend, app.frames, app.sizes
    );
    Ok(())
}
