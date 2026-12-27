//! Lower SVG filter primitives and track their canvas-space source domains.
use self::{
    color::{color_matrix_to_filter, component_transfer_to_filter, nearly_eq},
    primitives::{
        composite_operator, convolve_matrix_to_filter, diffuse_lighting_to_filter,
        displacement_map_to_filter, morphology_operator, specular_lighting_to_filter,
        turbulence_to_filter,
    },
};
use super::{
    SvgBuilder, SvgError,
    geometry::{
        filter_axis_scale, nonzero_rect_to_kurbo, transform_filter_radii,
        transform_filter_radius_x, transform_filter_radius_y, transform_filter_vector,
        transform_rect_to_bounds,
    },
};
use crate::BlurSampling;
use crate::{
    Canvas, Filter, Radius, Region,
    shared::{
        bounds::Bounds,
        layer::filter::{FilterInput, FilterPrimitive, FilterPrimitiveKind, blur_outset},
    },
};
use peniko::{
    Color, Mix,
    kurbo::{Affine, Rect},
};
use usvg::filtra_types as ft;

mod color;
mod primitives;

pub(super) struct SvgFilterLayer {
    pub(super) filter: Filter,
    pub(super) region: Region,
}

pub(super) fn svg_filter_layers(
    builder: &SvgBuilder,
    canvas: &mut Canvas,
    filters: &[std::sync::Arc<usvg::filter::Filter>],
    region_transform: Affine,
    content_transform: Affine,
) -> Result<Vec<SvgFilterLayer>, SvgError> {
    filters
        .iter()
        .filter_map(|filter| {
            svg_filter_layer(
                builder,
                canvas,
                filter.as_ref(),
                region_transform,
                content_transform,
            )
            .transpose()
        })
        .collect()
}

fn svg_filter_layer(
    builder: &SvgBuilder,
    canvas: &mut Canvas,
    filter: &usvg::filter::Filter,
    region_transform: Affine,
    content_transform: Affine,
) -> Result<Option<SvgFilterLayer>, SvgError> {
    let (width, height) = canvas.logical_size();
    let filter_rect = nonzero_rect_to_kurbo(filter.rect());
    let filter_bounds = transform_rect_to_bounds(filter_rect, region_transform)
        .intersect(Bounds::canvas(width.ceil() as u32, height.ceil() as u32));
    let mut graph = SvgFilterGraphBuilder::new(
        builder,
        canvas,
        region_transform,
        content_transform,
        filter_bounds,
    );
    graph.push_nodes(filter)?;
    let primitives = graph.into_primitives();

    if primitives.is_empty() {
        Ok(None)
    } else {
        Ok(Some(SvgFilterLayer {
            filter: Filter::Graph {
                primitives,
                fixed_region: true,
            },
            region: Region::rect(
                region_transform.transform_rect_bbox(filter_rect),
                Radius::ZERO,
            ),
        }))
    }
}

struct SvgFilterGraphBuilder<'a> {
    builder: &'a SvgBuilder,
    canvas: &'a mut Canvas,
    region_transform: Affine,
    content_transform: Affine,
    value_transform: Affine,
    filter_bounds: Bounds,
    primitives: Vec<FilterPrimitive>,
    source_regions: Vec<Bounds>,
}

struct LoweredSvgFilterPrimitive {
    primitive: FilterPrimitive,
    source_region: Bounds,
}

impl<'a> SvgFilterGraphBuilder<'a> {
    fn new(
        builder: &'a SvgBuilder,
        canvas: &'a mut Canvas,
        region_transform: Affine,
        content_transform: Affine,
        filter_bounds: Bounds,
    ) -> Self {
        Self {
            builder,
            canvas,
            region_transform,
            content_transform,
            value_transform: filter_axis_scale(region_transform),
            filter_bounds,
            primitives: Vec::new(),
            source_regions: Vec::new(),
        }
    }

    fn push_nodes(&mut self, filter: &usvg::filter::Filter) -> Result<(), SvgError> {
        // Filtra resolves implicit regions from earlier nodes. Preserve their order:
        // Input::Result indexes this exact sequence, including identity operations.
        for (node, rect) in filter.nodes().iter().zip(filter.subregions()) {
            let lowered = self.lower_primitive(node, rect)?;
            self.primitives.push(lowered.primitive);
            self.source_regions.push(lowered.source_region);
        }
        Ok(())
    }

    fn into_primitives(self) -> Vec<FilterPrimitive> {
        self.primitives
    }

    fn lower_primitive(
        &mut self,
        node: &ft::Node<usvg::Group>,
        rect: ft::Rect,
    ) -> Result<LoweredSvgFilterPrimitive, SvgError> {
        let primitive_rect = Rect::new(
            f64::from(rect.x),
            f64::from(rect.y),
            f64::from(rect.x + rect.width),
            f64::from(rect.y + rect.height),
        );
        let region = transform_rect_to_bounds(primitive_rect, self.region_transform);
        let (input, input2, kind) = match &node.primitive {
            ft::Primitive::GaussianBlur(blur) => {
                let (std_dev_x, std_dev_y) = transform_filter_radii(
                    self.value_transform,
                    blur.std_dev_x.max(0.0),
                    blur.std_dev_y.max(0.0),
                );
                let filter = Filter::Blur {
                    std_dev_x,
                    std_dev_y,
                    sampling: BlurSampling::default(),
                };
                (
                    self.node_input(node, 0, "feGaussianBlur")?,
                    None,
                    FilterPrimitiveKind::Filter(Box::new(filter)),
                )
            }
            ft::Primitive::DropShadow(shadow) => {
                let (offset_x, offset_y) =
                    transform_filter_vector(self.value_transform, shadow.dx, shadow.dy);
                let (std_dev_x, std_dev_y) = transform_filter_radii(
                    self.value_transform,
                    shadow.std_dev_x.max(0.0),
                    shadow.std_dev_y.max(0.0),
                );
                let filter = Filter::DropShadow {
                    offset_x,
                    offset_y,
                    std_dev: equal_std_dev(std_dev_x, std_dev_y, "anisotropic feDropShadow")?,
                    brush: filter_brush(shadow.color, shadow.opacity),
                };
                (
                    self.node_input(node, 0, "feDropShadow")?,
                    None,
                    FilterPrimitiveKind::Filter(Box::new(filter)),
                )
            }
            ft::Primitive::ColorMatrix(matrix) => {
                let kind = filter_to_primitive_kind(color_matrix_to_filter(matrix));
                (self.node_input(node, 0, "feColorMatrix")?, None, kind)
            }
            ft::Primitive::ComponentTransfer(transfer) => {
                let kind = filter_to_primitive_kind(component_transfer_to_filter(transfer));
                (self.node_input(node, 0, "feComponentTransfer")?, None, kind)
            }
            ft::Primitive::Blend(blend) => (
                self.node_input(node, 0, "feBlend")?,
                Some(self.node_input(node, 1, "feBlend")?),
                FilterPrimitiveKind::Blend {
                    mode: filter_mix(blend.mode),
                },
            ),
            ft::Primitive::Composite(composite) => (
                self.node_input(node, 0, "feComposite")?,
                Some(self.node_input(node, 1, "feComposite")?),
                FilterPrimitiveKind::Composite {
                    operator: composite_operator(composite.operator),
                },
            ),
            ft::Primitive::ConvolveMatrix(convolve) => (
                self.node_input(node, 0, "feConvolveMatrix")?,
                None,
                FilterPrimitiveKind::Filter(Box::new(convolve_matrix_to_filter(convolve)?)),
            ),
            ft::Primitive::DiffuseLighting(lighting) => (
                self.node_input(node, 0, "feDiffuseLighting")?,
                None,
                FilterPrimitiveKind::Filter(Box::new(diffuse_lighting_to_filter(
                    lighting,
                    self.region_transform,
                ))),
            ),
            ft::Primitive::DisplacementMap(displacement) => (
                self.node_input(node, 0, "feDisplacementMap")?,
                Some(self.node_input(node, 1, "feDisplacementMap")?),
                FilterPrimitiveKind::DisplacementMap(displacement_map_to_filter(
                    *displacement,
                    node.color_interpolation,
                    self.value_transform,
                )),
            ),
            ft::Primitive::Flood(flood) => (
                FilterInput::SourceGraphic,
                None,
                FilterPrimitiveKind::Filter(Box::new(Filter::Flood {
                    brush: filter_brush(flood.color, flood.opacity),
                })),
            ),
            ft::Primitive::Image(image) => (
                FilterInput::SourceGraphic,
                None,
                FilterPrimitiveKind::Image {
                    brush: self.builder.filter_image_to_brush(
                        self.canvas,
                        image,
                        self.filter_bounds,
                        primitive_rect,
                        self.region_transform,
                        self.content_transform,
                    )?,
                },
            ),
            ft::Primitive::Merge(_) => (
                FilterInput::SourceGraphic,
                None,
                FilterPrimitiveKind::Merge {
                    inputs: self.inputs(&node.inputs, "feMerge")?,
                },
            ),
            ft::Primitive::Morphology(morphology) => {
                // Preserve the parser's previous one-unit fallback on each
                // invalid axis before mapping primitive coordinates to pixels.
                let radius = |r: f32| if r > 0.0 { r } else { 1.0 };
                (
                    self.node_input(node, 0, "feMorphology")?,
                    None,
                    FilterPrimitiveKind::Filter(Box::new(Filter::Morphology {
                        radius_x: transform_filter_radius_x(
                            self.value_transform,
                            radius(morphology.radius_x),
                        ),
                        radius_y: transform_filter_radius_y(
                            self.value_transform,
                            radius(morphology.radius_y),
                        ),
                        operator: morphology_operator(morphology.operator),
                    })),
                )
            }
            ft::Primitive::Offset(offset) => {
                let (dx, dy) = transform_filter_vector(self.value_transform, offset.dx, offset.dy);
                (
                    self.node_input(node, 0, "feOffset")?,
                    None,
                    FilterPrimitiveKind::Filter(Box::new(Filter::Offset { dx, dy })),
                )
            }
            ft::Primitive::SpecularLighting(lighting) => (
                self.node_input(node, 0, "feSpecularLighting")?,
                None,
                FilterPrimitiveKind::Filter(Box::new(specular_lighting_to_filter(
                    lighting,
                    self.region_transform,
                ))),
            ),
            ft::Primitive::Tile(_) => {
                let input = self.node_input(node, 0, "feTile")?;
                (
                    input,
                    None,
                    FilterPrimitiveKind::Tile {
                        source_region: self.input_source_region(input),
                    },
                )
            }
            ft::Primitive::Turbulence(turbulence) => (
                FilterInput::SourceGraphic,
                None,
                FilterPrimitiveKind::Turbulence(turbulence_to_filter(
                    turbulence,
                    node.color_interpolation,
                    self.region_transform,
                    self.filter_bounds,
                )),
            ),
        };
        let source_region = self.output_source_region(input, input2, &kind, region);
        Ok(LoweredSvgFilterPrimitive {
            primitive: FilterPrimitive {
                input,
                input2,
                region,
                linear_rgb: node.color_interpolation == ft::ColorInterpolation::LinearRgb,
                kind,
            },
            source_region,
        })
    }

    #[allow(
        clippy::expect_used,
        reason = "Blend and composite lowering supply both inputs before source-region analysis"
    )]
    fn output_source_region(
        &self,
        input: FilterInput,
        input2: Option<FilterInput>,
        kind: &FilterPrimitiveKind,
        region: Bounds,
    ) -> Bounds {
        let region = region.intersect(self.filter_bounds);
        // Use the lowered parameters: their transforms and resolved graph edges
        // already define the exact values consumed by the renderer.
        let source_region = match kind {
            FilterPrimitiveKind::Image { .. } | FilterPrimitiveKind::Turbulence(_) => region,
            FilterPrimitiveKind::Filter(filter) => match filter.as_ref() {
                Filter::Flood { .. } => region,
                Filter::Blur {
                    std_dev_x,
                    std_dev_y,
                    ..
                } => self
                    .input_source_region(input)
                    .outset(blur_outset(std_dev_x.max(*std_dev_y))),
                Filter::Morphology {
                    radius_x,
                    radius_y,
                    operator,
                } => {
                    let radius = match operator {
                        crate::MorphologyOperator::Dilate => {
                            radius_x.max(*radius_y).max(0.0).ceil() as u32
                        }
                        crate::MorphologyOperator::Erode => 0,
                    };
                    self.input_source_region(input).outset(radius)
                }
                _ => self.input_source_region(input),
            },
            FilterPrimitiveKind::Blend { .. } => {
                self.input_source_region(input)
                    .union(self.input_source_region(
                        input2.expect("feBlend lowering produced no second input"),
                    ))
            }
            FilterPrimitiveKind::Composite { operator } => {
                let first = self.input_source_region(input);
                let second = self.input_source_region(
                    input2.expect("feComposite lowering produced no second input"),
                );
                match operator {
                    crate::CompositeOperator::In => first.intersect(second),
                    crate::CompositeOperator::Out => first,
                    _ => first.union(second),
                }
            }
            FilterPrimitiveKind::DisplacementMap(displacement) => {
                self.input_source_region(input).outset(
                    (displacement.scale_x.abs().max(displacement.scale_y.abs()) * 0.5).ceil()
                        as u32,
                )
            }
            FilterPrimitiveKind::Merge { inputs } => inputs
                .iter()
                .map(|input| self.input_source_region(*input))
                .fold(Bounds::new(0, 0, 0, 0), Bounds::union),
            FilterPrimitiveKind::Tile { source_region } => {
                if source_region.is_empty() {
                    return Bounds::new(0, 0, 0, 0);
                }
                region
            }
            FilterPrimitiveKind::Identity => self.input_source_region(input),
            FilterPrimitiveKind::ShaderPipeline { .. } => {
                unreachable!("SVG lowering only produces built-in primitives")
            }
        };
        source_region.intersect(region)
    }

    fn input_source_region(&self, input: FilterInput) -> Bounds {
        match input {
            FilterInput::SourceGraphic | FilterInput::SourceAlpha => self.filter_bounds,
            FilterInput::Primitive(index) => self.source_regions[index],
        }
    }

    fn node_input(
        &self,
        node: &ft::Node<usvg::Group>,
        index: usize,
        primitive: &str,
    ) -> Result<FilterInput, SvgError> {
        let input = node
            .inputs
            .get(index)
            .ok_or_else(|| SvgError::unsupported(format!("{primitive} missing input")))?;
        self.input(input, primitive)
    }

    fn input(&self, input: &ft::Input, primitive: &str) -> Result<FilterInput, SvgError> {
        match *input {
            ft::Input::SourceGraphic => Ok(FilterInput::SourceGraphic),
            ft::Input::SourceAlpha => Ok(FilterInput::SourceAlpha),
            ft::Input::Result(index) if index < self.primitives.len() => {
                Ok(FilterInput::Primitive(index))
            }
            ft::Input::Result(_) => Err(SvgError::unsupported(format!("{primitive} input graph"))),
        }
    }

    fn inputs(&self, inputs: &[ft::Input], primitive: &str) -> Result<Vec<FilterInput>, SvgError> {
        inputs
            .iter()
            .map(|input| self.input(input, primitive))
            .collect()
    }
}

fn filter_brush(color: ft::Color, opacity: f32) -> crate::Brush {
    crate::Brush::Solid(Color::new([color.r, color.g, color.b, color.a * opacity]))
}

const fn filter_mix(mode: ft::BlendMode) -> Mix {
    match mode {
        ft::BlendMode::Normal => Mix::Normal,
        ft::BlendMode::Multiply => Mix::Multiply,
        ft::BlendMode::Screen => Mix::Screen,
        ft::BlendMode::Overlay => Mix::Overlay,
        ft::BlendMode::Darken => Mix::Darken,
        ft::BlendMode::Lighten => Mix::Lighten,
        ft::BlendMode::ColorDodge => Mix::ColorDodge,
        ft::BlendMode::ColorBurn => Mix::ColorBurn,
        ft::BlendMode::HardLight => Mix::HardLight,
        ft::BlendMode::SoftLight => Mix::SoftLight,
        ft::BlendMode::Difference => Mix::Difference,
        ft::BlendMode::Exclusion => Mix::Exclusion,
        ft::BlendMode::Hue => Mix::Hue,
        ft::BlendMode::Saturation => Mix::Saturation,
        ft::BlendMode::Color => Mix::Color,
        ft::BlendMode::Luminosity => Mix::Luminosity,
    }
}

fn filter_to_primitive_kind(filter: Option<Filter>) -> FilterPrimitiveKind {
    match filter {
        Some(filter) => FilterPrimitiveKind::Filter(Box::new(filter)),
        None => FilterPrimitiveKind::Identity,
    }
}

fn equal_std_dev(x: f32, y: f32, feature: &str) -> Result<f32, SvgError> {
    if nearly_eq(x, y) {
        Ok(x)
    } else {
        Err(SvgError::unsupported(feature))
    }
}

#[cfg(test)]
mod tests;
