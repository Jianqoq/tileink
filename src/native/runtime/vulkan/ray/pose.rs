//! BLAS input and hit reconstruction share a single device-local vertex buffer.
use super::*;

pub(in crate::native::runtime::vulkan) struct Pose {
    pub(in crate::native::runtime::vulkan) vertices: Rc<Arena>,
    pub(super) previous: bool,
    pub(super) upload: bool,
}
impl Storage {
    /// Match the actual bottom-level build list, including first builds and
    /// refits. A TLAS-only update must not touch a retained pose.
    pub(in crate::native) fn pose_updates(
        &self,
    ) -> impl Iterator<Item = (usize, crate::native::runtime::buffer::Allocation)> + '_ {
        self.build_meshes.iter().filter_map(|&index| {
            let pose = self.poses[index].as_ref().filter(|p| p.upload)?;
            Some((
                index,
                crate::native::runtime::buffer::Allocation::Vulkan(Rc::clone(&pose.vertices)),
            ))
        })
    }
}
