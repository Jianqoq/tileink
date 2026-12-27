use super::*;
use crate::SvgOptions;
use peniko::kurbo::Rect;
use usvg::Node;

fn with_filter<T>(
    body: &str,
    transform: Affine,
    f: impl FnOnce(SvgFilterGraphBuilder<'_>, &usvg::filter::Filter) -> T,
) -> T {
    let tree = usvg::Tree::from_str(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80"><defs><filter id="f" filterUnits="userSpaceOnUse" primitiveUnits="userSpaceOnUse" x="0" y="0" width="100" height="80">{body}</filter></defs><rect width="100" height="80" filter="url(#f)"/></svg>"#), &usvg::Options::default(), &usvg::Resolvers::default()).unwrap();
    let Node::Group(group) = &tree.root().children()[0] else {
        panic!("filtered group");
    };
    let filter = &group.filters()[0];
    let builder = SvgBuilder::new(SvgOptions::default());
    let mut canvas = Canvas::new(100, 80, 1.0);
    let graph = SvgFilterGraphBuilder::new(
        &builder,
        &mut canvas,
        transform,
        transform,
        Bounds::canvas(100, 80),
    );
    f(graph, filter)
}

#[test]
fn merge_and_tile_preserve_union_and_empty_input_domains() {
    for (body, expected) in [
        (
            r#"<feFlood x="10" y="12" width="20" height="18" result="a"/><feFlood x="35" y="20" width="8" height="7" result="b"/><feMerge result="merged"><feMergeNode in="a"/><feMergeNode in="b"/></feMerge><feTile in="merged"/>"#,
            Bounds::new(10, 12, 43, 30),
        ),
        (
            r#"<feFlood x="110" y="0" width="10" height="10" result="a"/><feMerge result="merged"><feMergeNode in="a"/></feMerge><feTile in="merged"/>"#,
            Bounds::new(0, 0, 0, 0),
        ),
    ] {
        with_filter(body, Affine::IDENTITY, |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            let FilterPrimitiveKind::Tile { source_region } = graph.primitives.last().unwrap().kind
            else {
                panic!("tile");
            };
            if expected.is_empty() {
                assert!(source_region.is_empty());
                assert!(graph.source_regions.last().unwrap().is_empty());
            } else {
                assert_eq!(source_region, expected);
                assert_eq!(
                    *graph.source_regions.last().unwrap(),
                    Bounds::canvas(100, 80)
                );
            }
        });
    }
}

#[test]
fn implicit_primitive_subregions_clip_expansion_to_the_input() {
    // SVG filter effects inherit their input subregion unless explicitly enlarged.
    // A blur followed by dilation must not leak into adjacent tiles.
    with_filter(
        r#"<feFlood x="10" y="10" width="5" height="5"/><feGaussianBlur stdDeviation="1 2"/><feMorphology operator="dilate" radius="1 2"/>"#,
        Affine::scale_non_uniform(2.0, 1.0),
        |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            assert_eq!(graph.source_regions, [Bounds::new(20, 10, 30, 15); 3]);
        },
    );
}

#[test]
fn blur_and_dilation_track_transformed_source_domains() {
    with_filter(
        r#"<feFlood x="10" y="10" width="5" height="5"/><feGaussianBlur stdDeviation="1 2" x="0" y="0" width="100" height="80"/><feMorphology operator="dilate" radius="1 2"/>"#,
        Affine::scale_non_uniform(2.0, 1.0),
        |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            assert_eq!(
                graph.source_regions,
                [
                    Bounds::new(20, 10, 30, 15),
                    Bounds::new(14, 4, 36, 21),
                    Bounds::new(12, 2, 38, 23)
                ]
            );
        },
    );
}

#[test]
fn filter_regions_keep_affine_rectangle_bounds() {
    let transform = Affine::new([1.0, 0.25, -0.5, 1.0, 3.0, -4.0]);
    with_filter("<feFlood/>", transform, |graph, filter| {
        let layer = svg_filter_layer(graph.builder, graph.canvas, filter, transform, transform)
            .unwrap()
            .unwrap();
        let Region::Rect { rect, radius } = layer.region else {
            panic!("rectangular filter region");
        };
        assert_eq!(
            rect,
            transform.transform_rect_bbox(Rect::new(0.0, 0.0, 100.0, 80.0))
        );
        assert_eq!(
            [
                radius.top_left,
                radius.top_right,
                radius.bottom_right,
                radius.bottom_left
            ],
            [0.0; 4]
        );
    });
}

#[test]
fn convolve_matrix_resolves_omitted_targets_and_divisor() {
    // The usvg filter graph now preserves omitted attributes. The renderer
    // needs explicit, valid coordinates and a nonzero divisor for every node.
    for (kernel, divisor) in [("1 2 1", 4.0), ("-1 2 -1", 1.0), ("0.1 0.2 -0.3", 1.0)] {
        let body = format!(r#"<feConvolveMatrix order="3 1" kernelMatrix="{kernel}"/>"#);
        with_filter(&body, Affine::IDENTITY, |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            let FilterPrimitiveKind::Filter(effect) = &graph.primitives[0].kind else {
                panic!("expected convolution");
            };
            let Filter::ConvolveMatrix(matrix) = effect.as_ref() else {
                panic!("expected kernel");
            };
            assert_eq!((matrix.target_x, matrix.target_y), (1, 0));
            assert_eq!(matrix.divisor, divisor);
        });
    }
}

#[test]
fn indexed_inputs_preserve_identity_stages_and_source_alpha() {
    let body = r#"<feColorMatrix in="SourceAlpha" result="first"/><feOffset in="first" dx="4"/>"#;
    with_filter(body, Affine::IDENTITY, |mut graph, filter| {
        graph.push_nodes(filter).unwrap();
        assert_eq!(graph.primitives[0].input, FilterInput::SourceAlpha);
        assert_eq!(graph.primitives[1].input, FilterInput::Primitive(0));
    });
}

#[test]
fn malformed_convolution_keeps_a_transparent_result_in_the_graph() {
    for attributes in [
        r#"order="2" kernelMatrix="1 0 1""#,
        r#"order="1" kernelMatrix="1" divisor="0""#,
        r#"order="1" kernelMatrix="1" targetY="-1""#,
        r#"order="1" kernelMatrix="1" targetX="1""#,
        "",
    ] {
        let body = format!(r#"<feConvolveMatrix {attributes}/><feOffset dx="2"/>"#);
        with_filter(&body, Affine::IDENTITY, |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            let FilterPrimitiveKind::Filter(effect) = &graph.primitives[0].kind else {
                panic!("expected transparent flood");
            };
            let Filter::Flood {
                brush: crate::Brush::Solid(color),
            } = effect.as_ref()
            else {
                panic!("expected solid flood");
            };
            assert_eq!(color.components[3], 0.0);
            assert_eq!(graph.primitives[1].input, FilterInput::Primitive(0));
        });
    }
}

#[test]
fn invalid_turbulence_frequency_resets_the_pair() {
    with_filter(
        r#"<feTurbulence baseFrequency="0.2 -1"/>"#,
        Affine::IDENTITY,
        |mut graph, filter| {
            graph.push_nodes(filter).unwrap();
            let FilterPrimitiveKind::Turbulence(value) = &graph.primitives[0].kind else {
                panic!("expected turbulence");
            };
            assert_eq!((value.base_frequency_x, value.base_frequency_y), (0.0, 0.0));
        },
    );
}

#[test]
fn lowering_normalizes_out_of_range_svg_parameters_before_scaling() {
    let body = r#"<feGaussianBlur stdDeviation="-3 4"/><feMorphology radius="0 3"/><feColorMatrix type="saturate" values="-1"/><feSpecularLighting specularExponent="0"><feDistantLight/></feSpecularLighting>"#;
    with_filter(body, Affine::scale(2.0), |mut graph, filter| {
        graph.push_nodes(filter).unwrap();
        let effects: Vec<_> = graph
            .primitives
            .iter()
            .map(|node| match &node.kind {
                FilterPrimitiveKind::Filter(effect) => effect.as_ref(),
                _ => panic!("expected filter"),
            })
            .collect();
        assert!(matches!(
            effects[0],
            Filter::Blur {
                std_dev_x: 0.0,
                std_dev_y: 8.0,
                ..
            }
        ));
        assert!(matches!(
            effects[1],
            Filter::Morphology {
                radius_x: 2.0,
                radius_y: 6.0,
                ..
            }
        ));
        assert!(matches!(effects[2], Filter::Saturate(0.0)));
        assert!(matches!(effects[3], Filter::Flood { .. }));
    });
}
