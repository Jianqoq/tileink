//! Device-local transfer of the evaluated float4 triples to the BLAS and
//! the indexed vertex lookup used by hit reconstruction.
use super::*;
use crate::native::runtime::{ray::PoseInput, texture::Allocation, vulkan::compute_texture::Image};
pub(in crate::native::runtime::vulkan) struct Pose {
    pub(in crate::native::runtime::vulkan) vertices: Rc<Arena>,
    pub(super) previous: bool,
    image: Rc<Image>,
}
impl Pose {
    pub(super) fn new(input: &PoseInput, vertices: Rc<Arena>, previous: bool) -> Self {
        let Allocation::Vulkan(image) = &input.image.allocation;
        Self {
            vertices,
            image: std::rc::Rc::clone(image),
            previous,
        }
    }
    pub(super) fn record(&self, cmd: vk::CommandBuffer) {
        self.image.readback(cmd, self.vertices.buffers[0], 0);
        self.image.transition(
            cmd,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::ImageLayout::GENERAL,
        );
    }
}
