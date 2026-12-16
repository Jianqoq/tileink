//! Describe logical bindings, independently of backend memory placement.
//! An extent is charged once per command, even for aliased table entries.
use super::super::{
    compute::{Resource, ResourceId},
    graphics,
};
use super::{Command, ComputeBatch, GpuResourceUse};
use crate::native::shaders::BindingKind;

#[derive(Default)]
pub(super) struct Footprint {
    pub name: String,
    pub layout: Option<String>,
    pub grid: Option<[u32; 3]>,
    pub indirect: bool,
    pub resources: Vec<GpuResourceUse>,
    pub bytes: u64,
}
impl Footprint {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
    fn bind(&mut self, batch: &ComputeBatch, id: ResourceId, read: bool, write: bool) {
        let index = id.index();
        if let Some(found) = self.resources.iter_mut().find(|r| r.index == index) {
            found.read |= read;
            found.write |= write;
            return;
        }
        let res = &batch.resources()[index];
        let (kind, bytes) = match res {
            Resource::Sampler(_) => return,
            Resource::TextureTable(ids) => {
                for &member in ids {
                    self.bind(batch, member, read, write);
                }
                return;
            }
            Resource::Acceleration(a) => ("acceleration", a.native.bytes().into_iter().sum()),
            Resource::Texture(_) => ("texture", res.byte_len() as u64),
            _ => ("buffer", res.byte_len() as u64),
        };
        self.bytes += bytes;
        self.resources.push(GpuResourceUse {
            index,
            kind,
            bytes,
            read,
            write,
        });
    }
    pub fn command(batch: &ComputeBatch, cmd: &Command) -> Self {
        match cmd {
            Command::Dispatch(i) => {
                let pass = &batch.passes()[*i];
                let mut result = Self::new(pass.entry());
                result.layout = Some(pass.key().to_owned());
                for &(binding, id) in &pass.bindings {
                    // Storage buffers may also perform read-modify-write.
                    result.bind(
                        batch,
                        id,
                        binding.kind != BindingKind::TextureWrite,
                        binding.kind.writable(),
                    );
                }
                if let Some((id, _)) = pass.dispatch_args {
                    result.indirect = true;
                    result.bind(batch, id, true, false);
                } else {
                    result.grid = Some(pass.grid);
                }
                result
            }
            Command::BuildScene(id, input) => {
                let mut result = Self::new("build_scene");
                result.bind(batch, *id, true, true);
                if let Some(source) = input {
                    result.bind(batch, *source, true, false);
                }
                result
            }
            Command::CopyTexture(copy) => {
                let mut result = Self::new("copy_texture");
                result.bind(batch, copy.source, true, false);
                result.bind(batch, copy.destination, false, true);
                if let Resource::Texture(t) = &batch.resources()[copy.source.index()] {
                    let [w, h, d] = copy.extent;
                    let bytes = t.blocks().map_or_else(
                        || w as usize * h as usize * t.format.bytes_per_pixel(),
                        |f| f.level_bytes([w, h]).unwrap_or_default(),
                    );
                    result.bytes = bytes as u64 * u64::from(d);
                }
                result
            }
            Command::Reconstruct => {
                let mut result = Self::new("reconstruct");
                if let Some(pass) = &batch.reconstruction {
                    for (i, &id) in pass.images.iter().enumerate() {
                        result.bind(batch, id, i != 3, i == 3);
                    }
                }
                result
            }
        }
    }
    pub fn graphics(batch: &ComputeBatch, pass: &graphics::Pass) -> Self {
        let mut result = Self::new("graphics");
        result.bind(batch, pass.target, false, true);
        for run in pass.runs() {
            for id in pass.textures(&run) {
                result.bind(batch, id, true, false);
            }
        }
        for id in [pass.indirect, pass.meshlet_args].into_iter().flatten() {
            result.bind(batch, id, true, false);
            result.indirect = true;
        }
        result
    }
    pub fn transfers(batch: &ComputeBatch, setup: bool) -> Self {
        let mut result = Self::new(if setup { "setup" } else { "finish" });
        if setup {
            for (index, res) in batch.resources().iter().enumerate() {
                let bytes = res.bytes().len() as u64;
                if bytes > 0 {
                    let kind = if matches!(res, Resource::Texture(_)) {
                        "texture"
                    } else {
                        "buffer"
                    };
                    result.resources.push(GpuResourceUse {
                        index,
                        kind,
                        bytes,
                        read: false,
                        write: true,
                    });
                    result.bytes += bytes;
                }
            }
        } else {
            for &id in batch.outputs() {
                result.bind(batch, id, true, false);
            }
        }
        result
    }
}
