//! Canvas recording entry points, grouped by resource and geometry semantics.
mod batches;
mod images;
mod paths;
mod rectangles;
mod shadows;
mod shapes;
mod text;

use super::*;
pub use batches::DrawBatch;
