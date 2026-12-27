//! Native SVG fixture loading with bundled fonts.
use peniko::kurbo::Affine;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tileink::{Canvas, SvgOptions};

pub fn load_svg_scene(
    input: impl AsRef<Path>,
    target_width: u32,
) -> Result<(Canvas, u32, u32), Box<dyn std::error::Error>> {
    let input = input.as_ref();
    let data = fs::read(input)?;
    let tree = parse_svg(&data, input.parent())?;
    svg_tree_to_scene(&tree, target_width)
}

pub fn parse_svg(data: &[u8], resources: Option<&Path>) -> Result<usvg::Tree, usvg::Error> {
    let options = usvg::Options {
        resources_dir: resources.map(Path::to_path_buf),
        font_family: "Noto Serif".into(),
        ..usvg::Options::default()
    };
    let fonts = usvg::FontdbResolver::new(load_svg_fonts);
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..usvg::Resolvers::default()
    };
    usvg::Tree::from_data(data, &options, &resolvers)
}

pub fn svg_tree_to_scene(
    tree: &usvg::Tree,
    target_width: u32,
) -> Result<(Canvas, u32, u32), Box<dyn std::error::Error>> {
    let size = tree
        .size()
        .to_int_size()
        .scale_to_width(target_width)
        .ok_or("SVG size must be positive")?;
    let width = size.width();
    let height = size.height();
    let scale_x = f64::from(width) / f64::from(tree.size().width());
    let scale_y = f64::from(height) / f64::from(tree.size().height());
    let mut scene = Canvas::new(width, height, 1.0);
    scene.push_svg_with_options(
        tree,
        SvgOptions {
            transform: Affine::scale_non_uniform(scale_x, scale_y),
            ..SvgOptions::default()
        },
    )?;
    Ok((scene, width, height))
}

fn load_svg_fonts() -> usvg::fontdb::Database {
    let fonts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("svg")
        .join("fonts");
    let mut fontdb = usvg::fontdb::Database::new();
    fontdb.load_fonts_dir(fonts_dir);
    // Resolve generic SVG families to bundled faces; platform defaults may not be installed.
    fontdb.set_serif_family("Noto Serif");
    fontdb.set_sans_serif_family("Noto Sans");
    fontdb.set_monospace_family("Noto Mono");
    fontdb.set_cursive_family("Yellowtail");
    fontdb.set_fantasy_family("Sedgwick Ave Display");
    fontdb
}
