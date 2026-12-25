//! Source handles are immutable. Clones share both a decode and its GPU page.
//! The worker owns only host data and an exclusive, unsubmitted upload.
use super::super::{CutoutSupport, MeshLayout, graphics};
use super::{Geometry, Mesh, NativeContext, NativeError, Vertex, invalid};
use crate::native::runtime::ray::Lod;
use bytemuck::Zeroable;
use rayon::prelude::*;
use std::cell::RefCell;
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

type Generator = dyn Fn(&mut [Vertex], &mut [u32]) -> io::Result<()> + Send + Sync;

enum Reader {
    Fill(Box<Generator>),
    Files(PathBuf, PathBuf),
}

pub(super) struct Scratch {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Scratch {
    pub(super) fn matches(&self, page: &MeshPage) -> bool {
        self.vertices.len() == page.0.vertices && self.indices.len() == page.0.indices
    }

    pub(super) const fn bytes(&self) -> u64 {
        (self.vertices.len() * size_of::<Vertex>() + self.indices.len() * size_of::<u32>()) as u64
    }
}

fn read_file(path: &Path, buf: &mut [u8]) -> io::Result<()> {
    let size = buf.len();
    let span = size.div_ceil(rayon::current_num_threads()).max(1 << 20);
    buf.par_chunks_mut(span)
        .enumerate()
        .try_for_each(|(chunk, dst)| {
            let mut file = std::fs::File::open(path)?;
            if file.metadata()?.len() != size as u64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "mesh file size changed",
                ));
            }
            if chunk > 0 {
                file.seek(SeekFrom::Start((chunk * span) as u64))?;
            }
            file.read_exact(dst)
        })
}

struct Source {
    vertices: usize,
    indices: usize,
    read: Reader,
}

/// One immutable indexed mesh. Clone the handle to reuse the same content.
/// For a different asset revision create another handle, even when its
/// vertex and index counts have not changed.
#[derive(Clone)]
pub struct MeshPage(Arc<Source>);

impl MeshPage {
    /// Declare a reloadable mesh. The callback fills the supplied buffers
    /// on a worker thread, and can be invoked again after eviction. It may
    /// read files, decompress data or generate geometry procedurally.
    ///
    /// # Errors
    /// Rejects empty or unrepresentable triangle lists. Contents are validated
    /// on load with the same rules as [`Mesh::new`].
    pub fn new(
        vertices: usize,
        indices: usize,
        read: impl Fn(&mut [Vertex], &mut [u32]) -> io::Result<()> + Send + Sync + 'static,
    ) -> Result<Self, NativeError> {
        if !MeshLayout::valid_size(vertices, indices) {
            return Err(invalid("invalid streamed triangle list size"));
        }
        Ok(Self(Arc::new(Source {
            vertices,
            indices,
            read: Reader::Fill(Box::new(read)),
        })))
    }

    /// Read native-endian `Vertex` and `u32` arrays from two binary files.
    /// Counts come from the asset manifest. Both files remain unopened until
    /// a request is admitted. Keep them immutable for this handle's lifetime.
    ///
    /// # Errors
    /// Rejects invalid counts. File length, content and I/O errors surface
    /// when the page is required.
    pub fn from_files(
        vertices: usize,
        indices: usize,
        vertex_file: impl Into<PathBuf>,
        index_file: impl Into<PathBuf>,
    ) -> Result<Self, NativeError> {
        if !MeshLayout::valid_size(vertices, indices) {
            return Err(invalid("invalid streamed triangle list size"));
        }
        Ok(Self(Arc::new(Source {
            vertices,
            indices,
            read: Reader::Files(vertex_file.into(), index_file.into()),
        })))
    }

    /// Logical size of the uncompressed vertex and index buffers.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        (self.0.vertices * size_of::<Vertex>()) as u64 + (self.0.indices * size_of::<u32>()) as u64
    }

    pub(super) fn key(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub(super) fn reserve(
        &self,
        context: &NativeContext,
        free: &RefCell<graphics::UploadCache>,
    ) -> Result<(graphics::Transfer, bool), NativeError> {
        context
            .adapter
            .reserve_upload(
                free,
                self.0.vertices * size_of::<Vertex>(),
                self.0.indices * size_of::<u32>(),
            )
            .map_err(NativeError::Recording)
    }

    pub(super) fn decode(
        &self,
        upload: graphics::Transfer,
        cutouts: CutoutSupport,
        scratch: Option<Scratch>,
    ) -> Result<Decoded, String> {
        let recycled = scratch.is_some();
        let Scratch {
            vertices: mut v,
            indices: mut i,
        } = if let Some(scratch) = scratch {
            scratch
        } else {
            let (vertices, indices) = rayon::join(
                || bytemuck::allocation::try_zeroed_vec(self.0.vertices),
                || bytemuck::allocation::try_zeroed_vec(self.0.indices),
            );
            Scratch {
                vertices: vertices.map_err(|()| "cannot allocate vertex workspace")?,
                indices: indices.map_err(|()| "cannot allocate index workspace")?,
            }
        };
        match &self.0.read {
            Reader::Fill(read) => {
                // Never expose the contents of an unrelated asset to a callback.
                if recycled {
                    v.par_chunks_mut(4096)
                        .for_each(|chunk| chunk.fill(Vertex::zeroed()));
                    i.par_chunks_mut(16384).for_each(|chunk| chunk.fill(0));
                }
                read(&mut v, &mut i).map_err(|e| e.to_string())?;
            }
            Reader::Files(vb, ib) => {
                let (a, b) = rayon::join(
                    || read_file(vb, bytemuck::cast_slice_mut(&mut v)),
                    || read_file(ib, bytemuck::cast_slice_mut(&mut i)),
                );
                a.and(b).map_err(|e| e.to_string())?;
            }
        }
        // Write exclusively owned staging while inspecting the same host
        // data. No GPU can consume a transfer before validation succeeds.
        let (layout, filled) = rayon::join(
            || MeshLayout::decode(&v, &i, cutouts),
            || {
                upload
                    .write(bytemuck::cast_slice(&v), bytemuck::cast_slice(&i))
                    .map_err(|e| e.to_string())
            },
        );
        Ok(Decoded {
            filled: filled?,
            layout: layout?,
            scratch: Some(Scratch {
                vertices: v,
                indices: i,
            }),
        })
    }
}

pub(super) struct Decoded {
    pub(super) scratch: Option<Scratch>,
    filled: graphics::Filled,
    layout: MeshLayout,
}

impl Decoded {
    pub(super) fn upload(
        self,
        context: &NativeContext,
        free: &Rc<RefCell<graphics::UploadCache>>,
    ) -> Result<Mesh, NativeError> {
        let g = context
            .adapter
            .finish_upload(free, self.filled)
            .map_err(NativeError::Recording)?;
        let mut mesh = self.layout.finish(context, Geometry::Fixed(Rc::new(g)));
        // A page owns its BLAS lease. Evicting it also releases the reusable
        // acceleration storage, independently of the global geometry library.
        mesh.lod = Some(Lod::default().rigid_page());
        Ok(mesh)
    }
}
