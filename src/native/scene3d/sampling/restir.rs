//! Scene-independent `ReSTIR`.
//!
//! Inputs are evaluations of common path keys in
//! local sampling domains. The caller owns intersections and visibility.
//! Each view has its own history. Separate passes always read a frozen source.
mod catalog;
mod config;
pub use catalog::Request;
mod device;
mod packing;
pub(super) mod program;
pub use device::GpuRestir;
pub mod gris;
mod pairs;
mod path;
mod reference;
mod replay;
mod sparse;
mod tiles;
mod transport;
use super::{SamplingError, sequence::pcg};
pub use config::*;
pub use path::*;
pub use reference::{Estimate, Restir};
pub use replay::*;
pub use sparse::{GpuSparse, Inputs};
pub use tiles::CandidateTiles;

type Result<T> = std::result::Result<T, SamplingError>;
const fn invalid<T>(why: &'static str) -> Result<T> {
    Err(SamplingError(why))
}
