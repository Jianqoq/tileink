use super::{ComputeBatch, Resource, ResourceId, resource::UploadBytes};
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
    pub bytes: UploadBytes,
    /// Packed source offset, device destination offset, and byte count.
    pub copies: Vec<[u64; 3]>,
    pub accepted: Rc<Cell<bool>>,
}
/// Device-local work area private to an ordered producer and consumer.
/// The producer must initialize every byte its consumer reads in the same
/// batch. Inactive slots may remain unwritten. Never expose the underlying
/// buffer to uploads, readback, or users that expect persistent contents.
pub(in crate::native) struct PrivateScratch(Buffer);

impl PrivateScratch {
    pub(in crate::native) fn new(
        adapter: &crate::native::runtime::adapter::Adapter,
        bytes: usize,
    ) -> Result<Self> {
        Buffer::new(adapter, bytes).map(Self)
    }

    pub(in crate::native) fn bind(&self, batch: &mut ComputeBatch) -> Result<ResourceId> {
        batch.persistent_buffer(&self.0, &[], true)
    }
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

    /// Upload an immutable region before the GPU initializes all other
    /// live bytes of the same allocation in this batch.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(in crate::native) fn seed_buffer(
        &mut self,
        buffer: &Buffer,
        offset: usize,
        seed: &[u8],
    ) -> Result<ResourceId> {
        self.persistent_buffer(buffer, &[(offset, seed)], true)
    }

    fn persistent_buffer(
        &mut self,
        buffer: &Buffer,
        updates: &[(usize, &[u8])],
        overwrite: bool,
    ) -> Result<ResourceId> {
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
        let id = self.register_buffer(buffer, bytes.into(), copies)?;
        #[cfg(any(feature = "dx12", feature = "metal"))]
        if let Some(packet) = scatter {
            scatter::record(self, id, packet)?;
        }
        Ok(id)
    }

    /// A complete, already packed upload. Keep the producer's staging alive
    /// until submission, just as for an image upload.
    pub(in crate::native) fn upload_buffer_words(
        &mut self,
        buffer: &Buffer,
        words: Rc<Vec<u32>>,
    ) -> Result<ResourceId> {
        let size = buffer.state.size;
        if words.len() != size as usize / 4 {
            return Err("buffer upload size mismatch".into());
        }
        self.register_buffer(buffer, words.into(), vec![[0, 0, u64::from(size)]])
    }

    fn register_buffer(
        &mut self,
        buffer: &Buffer,
        bytes: UploadBytes,
        copies: Vec<[u64; 3]>,
    ) -> Result<ResourceId> {
        if self.resources.iter().any(|resource| matches!(resource, Resource::PersistentBuffer(old) if Rc::ptr_eq(&old.buffer.state, &buffer.state))) {
            return Err("persistent buffer already imported in this batch".into());
        }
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
        Ok(id)
    }
}
