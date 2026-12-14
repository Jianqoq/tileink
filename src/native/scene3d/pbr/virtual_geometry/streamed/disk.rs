//! Optional out-of-core payload storage. Only compressed bytes live in
//! this private scratch file. Its offsets are built from the mesh itself.
//! Every outstanding read owns the file until it completes.
use super::{Attributes, Mesh, NativeContext, Result, Vertex, invalid};
use std::{
    borrow::Cow,
    fs::File,
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub(super) struct Slice {
    file: Arc<Mutex<File>>,
    offset: u64,
    len: usize,
}
impl Slice {
    pub(super) fn read(&self) -> io::Result<Vec<u8>> {
        let mut data = vec![0; self.len];
        let mut file = self
            .file
            .lock()
            .map_err(|_| io::Error::other("geometry file unavailable"))?;
        file.seek(SeekFrom::Start(self.offset))?;
        file.read_exact(&mut data)?;
        drop(file);
        Ok(data)
    }
}

pub(super) enum Payload {
    Memory(Vec<u8>),
    Disk(Slice),
}
impl Payload {
    pub(super) const fn len(&self) -> usize {
        match self {
            Self::Memory(v) => v.len(),
            Self::Disk(s) => s.len,
        }
    }
    pub(super) fn bytes(&self) -> Result<Cow<'_, [u8]>> {
        match self {
            Self::Memory(v) => Ok(Cow::Borrowed(v)),
            Self::Disk(s) => s
                .read()
                .map(Cow::Owned)
                .map_err(|e| invalid(&e.to_string())),
        }
    }
}
pub(super) struct Writer {
    file: Arc<Mutex<File>>,
    output: BufWriter<File>,
    offset: u64,
}
impl Writer {
    fn new(path: &Path) -> io::Result<Self> {
        let file = tempfile::tempfile_in(path)?;
        Ok(Self {
            file: Arc::new(Mutex::new(file.try_clone()?)),
            output: BufWriter::new(file),
            offset: 0,
        })
    }
    pub(super) fn spill(&mut self, payload: &mut Payload) -> io::Result<()> {
        let Payload::Memory(data) = payload else {
            return Ok(());
        };
        let len = data.len();
        self.output.write_all(data)?;
        *payload = Payload::Disk(Slice {
            file: Arc::clone(&self.file),
            offset: self.offset,
            len,
        });
        self.offset += len as u64;
        Ok(())
    }
}
impl Mesh {
    /// Build a streamed mesh and release compressed refinements and exact
    /// topology to a temporary file in an existing directory. Only roots,
    /// traversal tables and the working set must stay resident. The camera
    /// uses resident parents while the worker reads requested child pages.
    /// Passes requiring exact topology can block on their first disk read.
    /// This still needs one mesh of import workspace. Tile large assets.
    /// # Errors
    /// Returns mesh errors or a failure to create or write the backing file.
    pub fn streamed_on_disk(
        ctx: &NativeContext,
        v: &[Vertex],
        i: &[u32],
        a: &[Attributes],
        bytes: usize,
        directory: impl AsRef<Path>,
    ) -> Result<Self> {
        let mut writer = Writer::new(directory.as_ref()).map_err(|e| invalid(&e.to_string()))?;
        let mut mesh = Self::streamed(ctx, v, i, a, bytes)?;
        let super::Geometry::Streamed(stream) = &mut mesh.geometry else {
            unreachable!()
        };
        let stream = std::rc::Rc::get_mut(stream)
            .ok_or_else(|| invalid("new stream unexpectedly shared"))?;
        stream
            .store
            .spill(&mut writer)
            .and_then(|()| writer.spill(&mut stream.exact.vertices))
            .and_then(|()| writer.spill(&mut stream.exact.indices))
            .and_then(|()| writer.output.flush())
            .map_err(|e| invalid(&e.to_string()))?;
        Ok(mesh)
    }
}

#[test]
fn temporary_payload_keeps_reader_alive_and_reports_short_reads() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut writer = Writer::new(dir.path())?;
    let mut first = Payload::Memory(vec![17; 4096]);
    let mut second = Payload::Memory(vec![91; 31]);
    writer.spill(&mut first)?;
    writer.spill(&mut second)?;
    writer.output.flush()?;
    drop(writer);
    assert_eq!(second.bytes().unwrap().as_ref(), [91; 31]);
    assert_eq!(first.bytes().unwrap().as_ref(), [17; 4096]);
    let Payload::Disk(slice) = second else {
        unreachable!()
    };
    slice.file.lock().unwrap().set_len(4096)?;
    assert!(slice.read().is_err());
    Ok(())
}

type Ready = rustc_hash::FxHashMap<usize, Vec<[f32; 4]>>;
pub(super) type Pending = std::sync::mpsc::Receiver<std::result::Result<Ready, String>>;
pub(super) fn collect(pending: &mut Option<Pending>) -> Result<(Ready, bool)> {
    use std::sync::mpsc::TryRecvError;
    if let Some(rx) = pending {
        match rx.try_recv() {
            Ok(data) => {
                *pending = None;
                return Ok((data.map_err(|e| invalid(&e))?, false));
            }
            Err(TryRecvError::Empty) => return Ok((Ready::default(), true)),
            Err(TryRecvError::Disconnected) => return Err(invalid("geometry page worker stopped")),
        }
    }
    Ok((Ready::default(), false))
}
pub(super) fn queue(jobs: Vec<(usize, Slice, usize)>) -> Pending {
    let (tx, rx) = std::sync::mpsc::channel();
    rayon::spawn_fifo(move || {
        let result = jobs
            .into_iter()
            .map(|(id, slice, count)| {
                let data = slice.read().map_err(|e| e.to_string())?;
                let texels = meshopt::decode_vertex_buffer::<[f32; 4]>(&data, count)
                    .map_err(|e| e.to_string())?;
                Ok((id, texels))
            })
            .collect();
        let _ = tx.send(result);
    });
    rx
}
