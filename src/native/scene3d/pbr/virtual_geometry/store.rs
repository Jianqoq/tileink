//! Independently decodable pages, with no external data trusted as geometry.
//! The private spill file is deleted with the last I/O task. Small assets and
//! hosts without a writable temp directory retain compressed blocks in RAM.
use super::{NativeError, Node, invalid};
use rayon::prelude::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{Arc, Mutex, mpsc},
};

// Every collapse preserves source vertex IDs. Exact passes already require
// the full vertex stream, so page in only the new topology. The vertex
// codec on u32 keeps the provoking vertex and triangle order unchanged.
type Result<T> = std::result::Result<T, String>;
pub(super) type Pending = mpsc::Receiver<Result<Vec<u32>>>;

#[derive(Clone, Copy)]
struct Info {
    vertices: usize,
    indices: usize,
    offset: usize,
    len: usize,
}
impl Info {
    fn encode(vertices: usize, indices: &[u32]) -> Result<(Self, Vec<u8>)> {
        let bytes = meshopt::encode_vertex_buffer(indices).map_err(|e| e.to_string())?;
        Ok((
            Self {
                vertices,
                indices: indices.len(),
                offset: 0,
                len: bytes.len(),
            },
            bytes,
        ))
    }

    fn decode(self, bytes: &[u8]) -> Result<Vec<u32>> {
        if bytes.len() != self.len {
            return Err("short geometry page".into());
        }
        let indices =
            meshopt::decode_vertex_buffer::<u32>(bytes, self.indices).map_err(|e| e.to_string())?;
        if indices.iter().any(|&i| i as usize >= self.vertices) {
            return Err("geometry page index out of bounds".into());
        }
        Ok(indices)
    }
}
enum Source {
    File(Mutex<File>),
    Memory(Vec<u8>),
}
impl Source {
    fn read(&self, info: Info) -> Result<Vec<u32>> {
        match self {
            Self::Memory(bytes) => info.decode(&bytes[info.offset..info.offset + info.len]),
            Self::File(file) => {
                let mut bytes = vec![0; info.len];
                {
                    let mut file = file.lock().map_err(|e| e.to_string())?;
                    file.seek(SeekFrom::Start(info.offset as u64))
                        .and_then(|_| file.read_exact(&mut bytes))
                        .map_err(|e| e.to_string())?;
                }
                info.decode(&bytes)
            }
        }
    }
}

pub(super) struct Store {
    info: Vec<Info>,
    source: Arc<Source>,
    pub compressed: usize,
}
impl Store {
    pub fn pack(vertices: usize, nodes: &mut [Node]) -> std::result::Result<Self, NativeError> {
        let mut bytes = Vec::new();
        let mut info = Vec::with_capacity(nodes.len());
        // Bound temporary compression scratch independently of the asset size.
        for group in nodes.chunks_mut(64) {
            let pages = group
                .par_iter_mut()
                .map(|node| Info::encode(vertices, &std::mem::take(&mut node.indices)))
                .collect::<Result<Vec<_>>>()
                .map_err(|e| invalid(&e))?;
            for (mut entry, data) in pages {
                entry.offset = bytes.len();
                bytes.extend(data);
                info.push(entry);
            }
        }
        let compressed = bytes.len();
        let source = if compressed >= 4 * 1024 * 1024
            && let Ok(mut file) = tempfile::tempfile()
            && file.write_all(&bytes).is_ok()
        {
            Source::File(Mutex::new(file))
        } else {
            Source::Memory(bytes)
        };
        Ok(Self {
            info,
            source: Arc::new(source),
            compressed,
        })
    }
    pub fn count(&self, id: usize) -> u32 {
        self.info[id].indices as u32
    }
    pub fn bytes(&self, id: usize) -> usize {
        self.info[id].indices * 4
    }
    pub fn root(&self, id: usize) -> Result<Vec<u32>> {
        self.source.read(self.info[id])
    }
    pub fn request(&self, id: usize) -> Pending {
        let (tx, rx) = mpsc::channel();
        let source = Arc::clone(&self.source);
        let info = self.info[id];
        rayon::spawn(move || {
            let _ = tx.send(source.read(info));
        });
        rx
    }
}
#[test]
fn indices_preserve_sparse_global_ids_and_provoking_vertices() {
    let ids = [70000, 8, 12, 12, 8, 70001];
    let (info, bytes) = Info::encode(70002, &ids).unwrap();
    assert_eq!(info.decode(&bytes).unwrap(), ids);
    assert!(info.decode(&bytes[1..]).is_err());
    assert!(
        Info {
            vertices: 70001,
            ..info
        }
        .decode(&bytes)
        .is_err()
    );
}
