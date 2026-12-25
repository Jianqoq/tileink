use super::*;
use tileink::Canvas;

fn request() -> RenderRequest {
    serde_json::from_value(serde_json::json!({
        "version":2,"size":[1280,720],"view":glam::Mat4::IDENTITY.to_cols_array(),"fov":1.,"near":0.01,"far":500.,
        "objects":[],"lights":[],"images":[],"sky":[0.,0.,0.],"yaw":0.,
        "samples":1,"bounces":6,"filter":"RR_RTXPT_F","mode":"Path","cache":"Off","reset":false
    })).unwrap()
}

fn draw(panel: &mut Panel, f: &RenderRequest) {
    panel.paint(
        &mut Canvas::new(f.size[0], f.size[1], 1.),
        f,
        "vulkan",
        None,
    );
}

fn click(panel: &Panel, action: Action) -> Event {
    Event::Click(
        panel
            .targets
            .iter()
            .find(|(_, a)| *a == action)
            .unwrap()
            .0
            .center(),
    )
}

#[test]
fn player_panel_toggles_without_invalidating_history_or_saving() {
    let mut f = request();
    let mut panel = Panel::new(Reflex::Off, true);
    draw(&mut panel, &f);
    assert!(panel.targets.is_empty());
    let command = panel.input(&mut f, None, [Event::TogglePanel]);
    assert!(!command.save && !command.home && !f.reset);
    draw(&mut panel, &f);
    let p = Some(panel.extent.center());
    assert!(panel.contains(p));
    let save = click(&panel, Action::Save);
    assert!(panel.input(&mut f, p, [save]).save);
    let close = click(&panel, Action::Hide);
    let ignored = click(&panel, Action::Sharc);
    panel.input(&mut f, p, [close, ignored]);
    assert!(!panel.contains(p) && !f.sharc && !f.reset);
    panel.input(&mut f, None, [Event::TogglePanel, Event::TogglePanel]);
    assert!(!panel.open);
}

#[test]
fn player_panel_clicks_validate_compatibility_even_in_one_message_batch() {
    let mut f = request();
    let mut panel = Panel::new(Reflex::Off, true);
    panel.input(&mut f, None, [Event::TogglePanel]);
    draw(&mut panel, &f);
    let events = [Action::Reflex(Reflex::Boost), Action::Queue].map(|a| click(&panel, a));
    panel.input(&mut f, None, events);
    assert_eq!(panel.reflex, Reflex::Boost);
    assert!(f.queue_ahead && !f.reset);
    let events = [
        Action::Sharc,
        Action::Orca,
        Action::Samples(4),
        Action::Lighting(50),
    ]
    .map(|a| click(&panel, a));
    panel.input(&mut f, None, events);
    assert!(f.reset && f.cache == Cache::Orca && f.sharc);
    assert!(f.samples == 1 && f.trace_percent.unwrap_or(100) == 100);
    f.reset = false;
    draw(&mut panel, &f);
    assert!(!panel.targets.iter().any(|(_, a)| *a == Action::Samples(4)));
    let off = click(&panel, Action::Orca);
    panel.input(&mut f, None, [off]);
    assert!(f.cache == Cache::Off && f.sharc && f.reset);
    let off = click(&panel, Action::Sharc);
    panel.input(&mut f, None, [off]);
    draw(&mut panel, &f);
    let events = [
        Action::Lighting(75),
        Action::Filter(Filter::Off),
        Action::Samples(2),
    ]
    .map(|a| click(&panel, a));
    panel.input(&mut f, None, events);
    assert!(f.filter == Filter::RtxptF && f.samples == 1 && f.trace_percent == Some(75));
    let full = click(&panel, Action::Lighting(100));
    panel.input(&mut f, None, [full]);
    let spp = click(&panel, Action::Samples(4));
    panel.input(&mut f, None, [spp]);
    draw(&mut panel, &f);
    assert_eq!(f.samples, 4);
    assert!(
        !panel
            .targets
            .iter()
            .any(|(_, a)| matches!(a, Action::Sharc | Action::Orca))
    );
}

#[test]
fn player_panel_small_window_and_unsupported_controls() {
    let mut f = request();
    f.filter = Filter::Off;
    f.size = [360, 390];
    f.bounces = 0;
    let mut panel = Panel::new(Reflex::Off, false);
    panel.reflex_unavailable = true;
    panel.input(&mut f, None, [Event::TogglePanel]);
    draw(&mut panel, &f);
    assert!(panel.max_scroll > 0.);
    assert!(!panel.targets.iter().any(|(_, a)| matches!(
        a,
        Action::Filter(Filter::Rtxpt | Filter::RtxptF)
            | Action::Reflex(Reflex::On | Reflex::Boost)
            | Action::Orca
            | Action::Sharc
            | Action::Roulette
            | Action::Bounces(33..)
    )));
    let p = Some(Point::new(150., 75.));
    panel.input(&mut f, p, [Event::Scroll(-30.)]);
    draw(&mut panel, &f);
    assert!(panel.extent.y1 <= f64::from(f.size[1]));
    let home = click(&panel, Action::Home);
    assert!(panel.input(&mut f, None, [home]).home);
}
