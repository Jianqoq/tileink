//! Decode on a dedicated worker. One queue serializes equal requests so two
//! hosts can share the same immutable result without locking during I/O.
use super::{Model, SharedModel, io};
use anyhow::{Context, Result, ensure};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{OnceLock, mpsc},
};

struct Dependency {
    path: PathBuf,
    resolved: PathBuf,
    digest: blake3::Hash,
    bytes: usize,
}
impl Dependency {
    fn unchanged(&self) -> bool {
        self.path.canonicalize().is_ok_and(|p| p == self.resolved)
            && io::read(&self.resolved).is_ok_and(|data| blake3::hash(&data) == self.digest)
    }
}
/// Track what was actually read, including nested MTLs and external glTF
/// buffers. A timestamp alone misses same-size saves on coarse filesystems.
pub(super) struct Files<'a> {
    dir: &'a Path,
    canonical: std::cell::OnceCell<PathBuf>,
    deps: Option<RefCell<Vec<Dependency>>>,
}
impl<'a> Files<'a> {
    pub fn new(dir: &'a Path, record: bool) -> Self {
        Self {
            dir,
            canonical: Default::default(),
            deps: record.then(RefCell::default),
        }
    }
    pub fn local(&self, path: &Path) -> Result<Vec<u8>> {
        // Pure in-memory assets need no backing directory. Resolve the
        // containment boundary lazily on the first actual filesystem read.
        let root = match self.canonical.get() {
            Some(root) => root,
            None => {
                let dir = self.dir.canonicalize()?;
                self.canonical.get_or_init(|| dir)
            }
        };
        let path = root.join(path);
        let resolved = path.canonicalize().context("missing asset resource")?;
        ensure!(
            resolved.starts_with(root),
            "asset escapes the model directory"
        );
        let data = io::read(&resolved)?;
        if let Some(deps) = &self.deps {
            deps.borrow_mut().push(Dependency {
                path,
                resolved,
                digest: blake3::hash(&data),
                bytes: data.len(),
            });
        }
        Ok(data)
    }
}

struct Entry {
    path: PathBuf,
    model: SharedModel,
    deps: Vec<Dependency>,
    cost: usize,
}

type Job = (PathBuf, mpsc::Sender<Result<SharedModel>>);
/// Bounded background loader. The byte budget accounts for source sizes and
/// main decoded arrays. Eviction never invalidates handles in active worlds.
#[derive(Clone)]
pub struct ModelCache(mpsc::SyncSender<Job>);

impl ModelCache {
    pub fn new(budget: usize) -> Result<Self> {
        let (send, queue) = mpsc::sync_channel::<Job>(128);
        std::thread::Builder::new()
            .name("tileink-models".into())
            .spawn(move || {
                let mut entries = VecDeque::new();
                for (path, reply) in queue {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        lookup(&mut entries, path, budget)
                    }))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("model decoder panicked")));
                    let _ = reply.send(result);
                }
            })?;
        Ok(Self(send))
    }
    /// Poll the receiver with try_recv on the window thread.
    pub fn request(&self, path: impl AsRef<Path>) -> Result<mpsc::Receiver<Result<SharedModel>>> {
        let (tx, rx) = mpsc::channel();
        self.0
            .try_send((std::path::absolute(path)?, tx))
            .map_err(|e| anyhow::anyhow!("asset queue: {e}"))?;
        Ok(rx)
    }
}

impl SharedModel {
    /// Shared Studio and runtime loader. Use on a project worker or at startup.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        static CACHE: OnceLock<Result<ModelCache, String>> = OnceLock::new();
        CACHE
            .get_or_init(|| ModelCache::new(256 << 20).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .request(path)?
            .recv()?
    }
    pub fn into_owned(self) -> Model {
        std::sync::Arc::unwrap_or_clone(self.0)
    }
}

fn lookup(entries: &mut VecDeque<Entry>, path: PathBuf, budget: usize) -> Result<SharedModel> {
    let path = path.canonicalize()?;
    if let Some(index) = entries.iter().position(|e| e.path == path) {
        let entry = entries.remove(index).unwrap();
        if entry.deps.iter().all(Dependency::unchanged) {
            let result = entry.model.clone();
            entries.push_back(entry);
            return Ok(result);
        }
    }
    let (model, deps) = {
        let dir = path.parent().context("missing model directory")?;
        let files = Files::new(dir, true);
        let name = path.file_name().context("missing model name")?;
        let bytes = files.local(Path::new(name))?;
        let mut model = Model::decode_files(name.to_string_lossy().into_owned(), &bytes, &files)?;
        let deps = files.deps.unwrap().into_inner();
        for dep in deps.iter().skip(1) {
            model.dependencies.push(dep.path.clone());
            if dep.path != dep.resolved {
                model.dependencies.push(dep.resolved.clone())
            }
        }
        model.dependencies.sort();
        model.dependencies.dedup();
        (SharedModel::from(model), deps)
    };
    use std::mem::size_of_val;
    let cost = deps.iter().map(|d| d.bytes).sum::<usize>()
        + size_of_val(model.nodes.as_slice())
        + size_of_val(model.materials.as_slice())
        + model
            .images
            .iter()
            .map(super::MaterialImage::bytes)
            .sum::<usize>()
        + model
            .primitives
            .iter()
            .map(|p| {
                size_of_val(p.vertices.as_slice())
                    + size_of_val(p.indices.as_slice())
                    + size_of_val(p.attributes.as_slice())
                    + p.colors
                        .iter()
                        .map(|c| size_of_val(c.as_slice()))
                        .sum::<usize>()
            })
            .sum::<usize>();
    if cost <= budget {
        let mut used = entries.iter().map(|e| e.cost).sum::<usize>();
        while used > budget - cost || entries.len() >= 128 {
            used -= entries.pop_front().unwrap().cost;
        }
        entries.push_back(Entry {
            path,
            model: model.clone(),
            deps,
            cost,
        });
    }
    Ok(model)
}
