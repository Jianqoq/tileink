//! Prefetch the original topology separately from the coarse ray cut. A
//! synchronous consumer can claim a queued job before a worker starts it.
use super::{Mesh, Payload, Result, invalid};
use std::sync::{Arc, OnceLock};

type Decoded = std::result::Result<(Vec<[u32; 22]>, Vec<u32>), String>;
pub(super) type Request = Arc<OnceLock<Decoded>>;

pub(super) fn decode(vertices: &Payload, count: usize, indices: &Payload, len: usize) -> Decoded {
    let v = meshopt::decode_vertex_buffer(&vertices.bytes().map_err(|e| e.to_string())?, count)
        .map_err(|e| e.to_string())?;
    let i = meshopt::decode_vertex_buffer(&indices.bytes().map_err(|e| e.to_string())?, len)
        .map_err(|e| e.to_string())?;
    Ok((v, i))
}
impl Mesh {
    /// Queue disk reads and decoding for a future exact query. Returns false
    /// while pending. Poll before requesting full topology to avoid waiting on
    /// disk. Decoded CPU data stays with this mesh until the next exact upload.
    /// In-memory meshes and live uploads have no disk dependency.
    /// # Errors
    /// Reports a failed read or decompression when polling a completed job.
    pub fn prefetch_exact(&self) -> Result<bool> {
        let Some(stream) = self.stream() else {
            return Ok(true);
        };
        let data = &stream.exact;
        let (Payload::Disk(v), Payload::Disk(i)) = (&data.vertices, &data.indices) else {
            return Ok(true);
        };
        if data.live.borrow().strong_count() != 0 {
            return Ok(true);
        }
        let mut slot = data.prefetch.borrow_mut();
        if let Some(request) = slot.as_ref() {
            return match request.get() {
                Some(Ok(_)) => Ok(true),
                Some(Err(e)) => Err(invalid(e)),
                None => Ok(false),
            };
        }
        let request = Request::default();
        *slot = Some(Arc::clone(&request));
        let (v, i, count, len) = (v.clone(), i.clone(), data.count, data.len);
        rayon::spawn_fifo(move || {
            if Arc::strong_count(&request) > 1 {
                request.get_or_init(|| decode(&Payload::Disk(v), count, &Payload::Disk(i), len));
            }
        });
        Ok(false)
    }
}
