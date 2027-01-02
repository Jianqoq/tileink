//! Stages for a path frame. The frame selects views and binds resources, while
//! each pass owns its GPU work.

pub(in crate::native::scene3d) mod filter;
pub(in crate::native::scene3d) mod graph;
pub mod inspect;
pub(in crate::native::scene3d) mod kernels;
pub(in crate::native::scene3d) mod light_feedback;
pub(in crate::native::scene3d) mod photons;
pub(in crate::native::scene3d) mod reference_film;
pub(in crate::native::scene3d) mod rr;
pub(in crate::native::scene3d) mod surface;
pub mod transport;
pub(in crate::native::scene3d) mod visibility;
pub(in crate::native::scene3d) mod visibility_debug;
