use super::{ComputeBatch, Resource, ResourceId};
use crate::native::runtime::{Result, buffer::Buffer};
use std::{cell::Cell, rc::Rc};

#[path = "buffers/packing.rs"]
mod packing;
use packing::{PackedUpdates, Upload};

#[cfg(any(feature = "dx12", feature = "metal", test))]
#[path = "buffers/scatter.rs"]
mod scatter;

pub struct BufferUpload {
    pub buffer: Buffer,
    pub bytes: Vec<u8>,
    /// Packed source offset, device destination offset, and byte count.
    pub copies: Vec<[u64; 3]>,
    pub accepted: Rc<Cell<bool>>,
}
impl ComputeBatch {
    /// A later consumer can read an earlier GPU producer in the same batch.
    /// Reuse its resource ID so transitions and memory barriers stay ordered.
    pub(crate) fn read_buffer(&mut self, buffer: &Buffer) -> Result<ResourceId> {
        if let Some(index)=self.resources.iter().position(|r|matches!(r,Resource::PersistentBuffer(u) if Rc::ptr_eq(&u.buffer.state,&buffer.state))){
            return Ok(ResourceId{owner:self.owner,index});
        }
        self.import_buffer(buffer, &[])
    }

    /// Range uploads precede this batch's compute commands. A buffer is imported
    /// once so later CPU recording cannot silently replace an earlier pass's data.
    pub fn import_buffer(
        &mut self,
        buffer: &Buffer,
        updates: &[(usize, &[u8])],
    ) -> Result<ResourceId> {
        self.persistent_buffer(buffer, updates, false)
    }

    /// The producer must cover the whole allocation before the first read.
    /// Only a successful submission publishes the resulting contents.
    pub(crate) fn overwrite_buffer(&mut self, buffer: &Buffer) -> Result<ResourceId> {
        self.persistent_buffer(buffer, &[], true)
    }

    fn persistent_buffer(
        &mut self,
        buffer: &Buffer,
        updates: &[(usize, &[u8])],
        overwrite: bool,
    ) -> Result<ResourceId> {
        if self.resources.iter().any(|resource| matches!(resource, Resource::PersistentBuffer(old) if Rc::ptr_eq(&old.buffer.state, &buffer.state))) {
            return Err("persistent buffer already imported in this batch".into());
        }
        if !(overwrite
            || buffer.state.initialized.get()
            || updates.len() == 1
                && updates[0].0 == 0
                && updates[0].1.len() == buffer.state.size as usize)
        {
            return Err("new persistent buffer requires a complete upload".into());
        }
        let upload = Upload::new(buffer.state.size, updates)?;
        #[cfg(any(feature = "dx12", feature = "metal"))]
        let (scatter, packed) = match scatter::packet(&upload) {
            Some(packet) => (Some(packet), PackedUpdates::default()),
            None => (None, upload.into_packed()),
        };
        #[cfg(not(any(feature = "dx12", feature = "metal")))]
        let packed = upload.into_packed();
        let PackedUpdates { bytes, copies } = packed;
        let id = ResourceId {
            owner: self.owner,
            index: self.resources.len(),
        };
        self.resources
            .push(Resource::PersistentBuffer(BufferUpload {
                buffer: buffer.clone(),
                bytes,
                copies,
                accepted: std::rc::Rc::clone(&self.accepted),
            }));
        #[cfg(any(feature = "dx12", feature = "metal"))]
        if let Some(packet) = scatter {
            scatter::record(self, id, packet)?;
        }
        Ok(id)
    }
}
