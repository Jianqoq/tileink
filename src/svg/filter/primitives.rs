//! Primitive parameter conversion after usvg has resolved SVG units.
use super::super::{SvgError, geometry::transform_filter_radii};
use crate::{
    Filter,
    shared::{
        bounds::Bounds,
        layer::filter::{
            ColorChannel, CompositeOperator, ConvolveEdgeMode, ConvolveMatrix, DiffuseLighting,
            DisplacementMap, LightSource, MorphologyOperator, SpecularLighting, Turbulence,
            TurbulenceKind,
        },
    },
};
use peniko::kurbo::Affine;
use usvg::filtra_types as ft;

pub(super) const fn composite_operator(operator: ft::CompositeOperator) -> CompositeOperator {
    match operator {
        ft::CompositeOperator::Over => CompositeOperator::Over,
        ft::CompositeOperator::In => CompositeOperator::In,
        ft::CompositeOperator::Out => CompositeOperator::Out,
        ft::CompositeOperator::Atop => CompositeOperator::Atop,
        ft::CompositeOperator::Xor => CompositeOperator::Xor,
        // Porter and Duff (1984) and W3C Compositing Level 1 (CREDITS.md, V4).
        // Porter-Duff lighter is the clamped sum of both premultiplied inputs.
        ft::CompositeOperator::Lighter => CompositeOperator::Arithmetic {
            k1: 0.,
            k2: 1.,
            k3: 1.,
            k4: 0.,
        },
        ft::CompositeOperator::Arithmetic { k1, k2, k3, k4 } => {
            CompositeOperator::Arithmetic { k1, k2, k3, k4 }
        }
    }
}

const fn transparent() -> Filter {
    Filter::Flood {
        brush: crate::Brush::Solid(peniko::Color::TRANSPARENT),
    }
}

pub(super) fn convolve_matrix_to_filter(convolve: &ft::ConvolveMatrix) -> Result<Filter, SvgError> {
    // Filtra leaves the SVG defaults unresolved. A zero-sum kernel uses one,
    // and the default anchor is the middle cell on each independent axis.
    let divisor = convolve.divisor.unwrap_or_else(|| {
        // Cancellation in decimal edge-detection kernels must not produce a tiny
        // divisor. Scale the tolerance with the weights so small kernels stay valid.
        let (sum, magnitude) = convolve
            .kernel
            .iter()
            .fold((0.0_f64, 0.0_f64), |(sum, magnitude), &v| {
                (sum + f64::from(v), magnitude + f64::from(v.abs()))
            });
        if sum.abs() <= f64::from(f32::EPSILON) * magnitude {
            1.0
        } else {
            sum as f32
        }
    });
    let target = |axis: Option<i32>, order: u32| {
        axis.map_or(Some(order / 2), |n| u32::try_from(n).ok())
            .filter(|&n| n < order)
    };
    // The parser now retains malformed kernels. Preserve the previous transparent
    // result and its index instead of submitting an invalid range to the GPU.
    let (Some(target_x), Some(target_y)) = (
        target(convolve.target_x, convolve.order_x),
        target(convolve.target_y, convolve.order_y),
    ) else {
        return Ok(transparent());
    };
    if convolve
        .order_x
        .checked_mul(convolve.order_y)
        .map(|n| n as usize)
        != Some(convolve.kernel.len())
        || !convolve.kernel.iter().all(|value| value.is_finite())
        || divisor == 0.0
        || !divisor.is_finite()
    {
        return Ok(transparent());
    }
    let edge_mode = match convolve.edge_mode {
        ft::EdgeMode::None => ConvolveEdgeMode::None,
        ft::EdgeMode::Duplicate => ConvolveEdgeMode::Duplicate,
        ft::EdgeMode::Wrap => ConvolveEdgeMode::Wrap,
        ft::EdgeMode::Mirror => return Err(SvgError::unsupported("feConvolveMatrix mirror edges")),
    };
    Ok(Filter::ConvolveMatrix(ConvolveMatrix {
        columns: convolve.order_x,
        rows: convolve.order_y,
        target_x,
        target_y,
        data: convolve.kernel.clone(),
        divisor,
        bias: convolve.bias,
        edge_mode,
        preserve_alpha: convolve.preserve_alpha,
    }))
}

const fn color_to_rgb(color: ft::Color) -> [f32; 3] {
    [color.r, color.g, color.b]
}

pub(super) fn diffuse_lighting_to_filter(
    lighting: &ft::DiffuseLighting,
    transform: Affine,
) -> Filter {
    Filter::DiffuseLighting(DiffuseLighting {
        surface_scale: lighting.surface_scale,
        diffuse_constant: lighting.diffuse_constant,
        lighting_color: color_to_rgb(lighting.lighting_color),
        light_source: light_source(lighting.light_source, transform),
    })
}

pub(super) fn specular_lighting_to_filter(
    lighting: &ft::SpecularLighting,
    transform: Affine,
) -> Filter {
    // Invalid specular exponents disable the primitive, retaining its result slot.
    if !(1.0..=128.0).contains(&lighting.specular_exponent) {
        return transparent();
    }
    Filter::SpecularLighting(SpecularLighting {
        surface_scale: lighting.surface_scale,
        specular_constant: lighting.specular_constant,
        specular_exponent: lighting.specular_exponent,
        lighting_color: color_to_rgb(lighting.lighting_color),
        light_source: light_source(lighting.light_source, transform),
    })
}

pub(super) fn turbulence_to_filter(
    turbulence: &ft::Turbulence,
    color_interpolation: ft::ColorInterpolation,
    transform: Affine,
    filter_bounds: Bounds,
) -> Turbulence {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    // baseFrequency is one SVG attribute. Reject the pair if either axis is invalid.
    let frequency = [turbulence.base_frequency_x, turbulence.base_frequency_y];
    let [base_frequency_x, base_frequency_y] =
        if frequency.iter().all(|&v| v.is_finite() && v >= 0.0) {
            frequency
        } else {
            [0.0; 2]
        };
    Turbulence {
        base_frequency_x,
        base_frequency_y,
        num_octaves: turbulence.num_octaves.max(0) as u32,
        seed: turbulence.seed as i32,
        stitch_tiles: turbulence.stitch_tiles,
        kind: turbulence_kind(turbulence.kind),
        linear_rgb: color_interpolation == ft::ColorInterpolation::LinearRgb,
        transform_x: e as f32,
        transform_y: f as f32,
        scale_x: a.hypot(c) as f32,
        scale_y: b.hypot(d) as f32,
        tile_x: filter_bounds.x0 as f32,
        tile_y: filter_bounds.y0 as f32,
        tile_width: filter_bounds.width() as f32,
        tile_height: filter_bounds.height() as f32,
    }
}

pub(super) fn displacement_map_to_filter(
    displacement: ft::DisplacementMap,
    color_interpolation: ft::ColorInterpolation,
    transform: Affine,
) -> DisplacementMap {
    let (scale_x, scale_y) =
        transform_filter_radii(transform, displacement.scale, displacement.scale);
    DisplacementMap {
        scale_x,
        scale_y,
        x_channel: color_channel(displacement.x_channel),
        y_channel: color_channel(displacement.y_channel),
        linear_rgb: color_interpolation == ft::ColorInterpolation::LinearRgb,
    }
}

const fn color_channel(channel: ft::ColorChannel) -> ColorChannel {
    match channel {
        ft::ColorChannel::R => ColorChannel::R,
        ft::ColorChannel::G => ColorChannel::G,
        ft::ColorChannel::B => ColorChannel::B,
        ft::ColorChannel::A => ColorChannel::A,
    }
}

const fn turbulence_kind(kind: ft::TurbulenceType) -> TurbulenceKind {
    match kind {
        ft::TurbulenceType::Turbulence => TurbulenceKind::Turbulence,
        ft::TurbulenceType::FractalNoise => TurbulenceKind::FractalNoise,
    }
}

fn light_source(source: ft::LightSource, transform: Affine) -> LightSource {
    // SVG light positions use primitive coordinates, while the lighting kernel uses canvas pixels.
    let point = |x: f32, y: f32| {
        let point = transform * peniko::kurbo::Point::new(f64::from(x), f64::from(y));
        (point.x as f32, point.y as f32)
    };
    let [a, b, c, d, _, _] = transform.as_coeffs();
    // Extend the 2D transform to the height axis without letting rotation or skew change depth.
    let z_scale = (a * d - b * c).abs().sqrt() as f32;
    match source {
        ft::LightSource::Distant(light) => LightSource::Distant {
            azimuth: light.azimuth,
            elevation: light.elevation,
        },
        ft::LightSource::Point(light) => {
            let (x, y) = point(light.x, light.y);
            LightSource::Point {
                x,
                y,
                z: light.z * z_scale,
            }
        }
        ft::LightSource::Spot(light) => {
            let (x, y) = point(light.x, light.y);
            let (points_at_x, points_at_y) = point(light.points_at_x, light.points_at_y);
            LightSource::Spot {
                x,
                y,
                z: light.z * z_scale,
                points_at_x,
                points_at_y,
                points_at_z: light.points_at_z * z_scale,
                specular_exponent: if light.specular_exponent >= 0.0 {
                    light.specular_exponent
                } else {
                    1.0
                },
                limiting_cone_angle: light.limiting_cone_angle,
            }
        }
    }
}

pub(super) const fn morphology_operator(operator: ft::MorphologyOperator) -> MorphologyOperator {
    match operator {
        ft::MorphologyOperator::Erode => MorphologyOperator::Erode,
        ft::MorphologyOperator::Dilate => MorphologyOperator::Dilate,
    }
}
