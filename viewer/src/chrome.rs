//! Shared workbench palette and 24-unit outline icons for native Shadcn controls.
use gfx_ui::Color;
use gfx_ui_shadcn::{
    style::Style,
    theme::{Mode, Theme},
};
pub const AXES: [Color; 3] = [
    Color::rgb(244, 110, 120),
    Color::rgb(126, 211, 139),
    Color::rgb(104, 166, 255),
];
pub const ACCENT: Color = Color::rgb(109, 208, 202);
pub fn theme() -> Theme {
    let theme = Theme::new(Mode::Dark, Style::Nova);
    let mut t = theme.tokens.get_val();
    t.radius = 5.;
    t.background = Color::rgb(29, 32, 38);
    t.card = Color::rgb(35, 39, 47);
    t.foreground = Color::rgb(232, 236, 242);
    t.popover = Color::rgb(41, 46, 55);
    t.popover_foreground = t.foreground;
    t.muted_foreground = Color::rgb(159, 170, 186);
    t.muted = Color::rgb(45, 50, 60);
    t.accent = Color::rgb(48, 55, 65);
    t.accent_foreground = t.foreground;
    t.secondary = Color::rgb(36, 66, 70);
    t.secondary_foreground = Color::rgb(144, 231, 222);
    t.primary = ACCENT;
    t.ring = ACCENT;
    t.input = Color::rgb(73, 81, 94);
    t.border = Color::rgb(49, 55, 66);
    theme.tokens.set(t);
    theme
}
pub fn accent(theme: &Theme, index: usize) {
    let mut tokens = theme.tokens.get_val();
    let (active, surface, ink) = if index == 0 {
        (ACCENT, Color::rgb(36, 66, 70), Color::rgb(144, 231, 222))
    } else if index == 1 {
        (
            Color::rgb(112, 172, 255),
            Color::rgb(36, 55, 82),
            Color::rgb(165, 201, 255),
        )
    } else {
        (
            Color::rgb(172, 145, 255),
            Color::rgb(58, 47, 86),
            Color::rgb(207, 193, 255),
        )
    };
    tokens.primary = active;
    tokens.ring = active;
    tokens.secondary = surface;
    tokens.secondary_foreground = ink;
    theme.tokens.set(tokens);
}
pub fn icon(path: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round" stroke-linecap="round"><path d="{path}"/></svg>"#
    )
}
pub const CUBE: &str = "M12 2 3 7v10l9 5 9-5V7L12 2ZM3 7l9 5 9-5M12 12v10";
pub fn symbol(label: &str) -> Option<String> {
    let d = match label {
        "Hierarchy" => "M4 3h6v5H4ZM7 8v10h5M7 12h5M12 10h8v4h-8ZM12 16h8v4h-8Z",
        "Inspector" => {
            "M4 6h8m4 0h4M4 12h3m4 0h9M4 18h10m4 0h2M12 4h4v4h-4ZM7 10h4v4H7ZM14 16h4v4h-4Z"
        }
        "Assets" => "M3 6h7l2 2h9v12H3ZM3 10h18",
        "Separate window" => "M10 5H4v15h15v-6M13 4h7v7m0-7L10 14",
        "Appearance" => {
            "M12 3a9 9 0 0 0 0 18c2 0 2-2 1-3s0-3 2-3h2c6 0 5-12-5-12ZM7 11h1m2-4h1m4 1h1"
        }
        "Viewport" => "M3 4H21V17H3ZM12 17V21M8 21h8",
        "Shortcuts" => "M2 5h20v14H2ZM6 9h1m3 0h1m3 0h1m3 0h1M6 12h1m3 0h1m3 0h1m3 0h1M8 15h8",
        "Playback" | "Play" | "Resume" => "M6 4l13 8-13 8Z",
        "Pause" => "M6 4h4v16H6ZM14 4h4v16h-4Z",
        "Step" => "M5 5l11 7-11 7ZM19 5v14",
        "Stop" => "M5 5h14v14H5Z",
        "New project…" => "M3 20V4h7l2 3h9v13H3ZM12 10v7M8.5 13.5h7",
        "Build and open…" => "M6 4l13 8-13 8ZM3 4v16",
        "Open project…" | "Open…" => "M3 19V5h7l2 3h8v3M3 19l3-8h16l-3 8H3Z",
        "Import model…" => "M12 16V3m-5 5 5-5 5 5M4 14v6h16v-6",
        "Save" => "M4 3h13l4 4v14H4zM8 3v6h8V3M8 21v-7h9v7",
        "Save as…" => "M12 21H3V3h13l3 3v3M7 3v6h7V3M13 21l1-4 6-6 3 3-6 6z",
        "Undo" => "m9 5-6 6 6 6M3 11h10q8 0 8 8",
        "Redo" => "m15 5 6 6-6 6m6-6H11q-8 0-8 8",
        "Duplicate" => "M8 8H21V21H8Z M4 16H3V3H16v1",
        "Delete" | "Remove component" => "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
        "Show selected" => "m3 3 18 18M5 7l-3 5q3 6 10 6l3-1M9 6q8-3 13 6l-2 3",
        "Hide selected" => "M2 12Q12-3 22 12Q12 27 2 12ZM15 12a3 3 0 1 0-6 0 3 3 0 1 0 6 0",
        "Reset transform" => "M4 10a8 8 0 1 1 1 7M4 4v6h6",
        "Focus" => "M12 2v5m0 10v5M2 12h5m10 0h5M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0",
        "Frame all" => "M3 9V3h6m6 0h6v6M3 15v6h6m6 0h6v-6",
        "Orbit" => "M5 6a10 5 -30 1 0 14 12A10 5 -30 1 0 5 6M14 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0",
        "Pan" => "M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3m12-6 3 3-3 3",
        "Interface" | "UI element" => "M3 5H21V19H3ZM3 10H21M9 10V19",
        "Transform" => CUBE,
        "Move" => "M4 19h16l-3-3m3 3-3 3M4 19V3L1 6m3-3 3 3M4 19 16 7h-5m5 0v5",
        "Rotate" => "M20 9a8 8 0 1 0 0 6M20 3v6h-6",
        "Scale" => "M4 14h6v6H4zM13 11l8-8m-6 0h6v6M4 10V4h6m10 10v6h-6",
        "Profiler" => "M2 12h5l3-9 4 18 3-9h5",
        "Split view" => "M3 4h18v16H3ZM12 4v16",
        "Set game camera" => "M3 7h4l2-3h6l2 3h4v13H3ZM16 13a4 4 0 1 1-8 0 4 4 0 0 1 8 0",
        "Auto frame game" => "M5 4v6h6M5 10a8 8 0 1 1 1 7",
        "Grid" => "M3 3h18v18H3zM3 9h18M3 15h18M9 3v18M15 3v18",
        "Material" => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M5 16 16 5M9 20l11-11M15 20l5-5",
        "Render" => "M3 7h5l2-3h4l2 3h5v13H3zM16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0",
        "Back to entity" => "M20 12H4m6-6-6 6 6 6",
        s if s.starts_with("Add ") => "M5 12h14M12 5v14",
        _ => return None,
    };
    Some(icon(d))
}
