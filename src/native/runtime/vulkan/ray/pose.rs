//! BLAS input and hit reconstruction share a single device-local vertex buffer.
use super::*;
use crate::native::runtime::buffer::{Allocation, State};

pub(in crate::native::runtime::vulkan) struct Pose {
    pub(in crate::native::runtime::vulkan) vertices: Rc<State>,
    pub(super) previous: bool,
    pub(super) upload: bool,
}
impl Pose {
    pub(in crate::native::runtime::vulkan) fn buffer(&self) -> &Arena {
        let Allocation::Vulkan(arena) = &self.vertices.allocation;
        arena
    }
}
impl Storage {
    /// Match the actual bottom-level build list, including first builds and
    /// refits. A TLAS-only update must not touch a retained pose.
    pub(in crate::native) fn pose_updates(&self) -> impl Iterator<Item = (usize, Rc<State>)> + '_ {
        self.build_meshes.iter().filter_map(|&index| {
            let pose = self.poses[index].as_ref().filter(|p| p.upload)?;
            Some((index, Rc::clone(&pose.vertices)))
        })
    }
}
