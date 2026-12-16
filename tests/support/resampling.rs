use tileink::scene3d::sampling::{restir::*, reuse::Surface};

pub fn path(n: usize, value: f32) -> Path {
    let edge = Edge {
        distance_squared: 1.,
        cosines: [0.5, 1.],
        pdf: [0.5, 0.25],
        continuation_pdf: 0.5,
        roughness: [0.5; 2],
        diffuse: false,
    };
    Path {
        rgb: [value; 3],
        visibility: 1.,
        endpoint: Endpoint::Emission,
        topology: 8,
        edges: vec![edge; n],
    }
}
pub fn frame(w: u32, h: u32) -> Frame {
    let pixel = Pixel {
        surface: Surface {
            id: 0xf123_4567,
            depth: 1.,
            normal: [0., 0., 1.],
        },
        motion: [0.; 2],
        alternate: None,
        primary_footprint: 1.,
        paths: vec![Some(path(1, 1.))],
        proposals: vec![Proposal::Draw { key: 0, pdf: 1. }],
    };
    Frame {
        size: [w, h],
        number: 0,
        generation: 0,
        pixels: vec![pixel; (w * h) as usize],
    }
}
