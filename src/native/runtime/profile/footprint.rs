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
                let mut geometry = std::collections::BTreeSet::new();
                result.layout = Some(pass.key().to_owned());
                for &(binding, id) in &pass.bindings {
                    // The mesh descriptor table shares a batch ID with the AS,
                    // but binds different native buffers.
                    if let Resource::Acceleration(a) = &batch.resources()[id.index()] {
                        let table = binding.kind == BindingKind::Read && binding.count > 1;
                        let (kind, size) = if table {
                            ("geometry", a.native.geometry_bytes(&mut geometry))
                        } else {
                            ("acceleration", a.native.bytes()[0])
                        };
                        if !result
                            .resources
                            .iter()
                            .any(|r| r.index == id.index() && r.kind == kind)
                        {
                            result.resources.push(GpuResourceUse {
                                index: id.index(),
                                kind,
                                bytes: size,
                                read: true,
                                write: false,
                            });
                            result.bytes += size;
                        }
                        continue;
                    }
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
            Command::BuildScene(id, input, positions) => {
                let mut result = Self::new("build_scene");
                result.bind(batch, *id, true, true);
                for source in input.iter().chain(positions) {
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
            Command::Reconstruct(index) => {
                let pass = &batch.reconstructions[*index];
                let mut result = Self::new(if pass.is_denoiser() {
                    "denoise"
                } else {
                    "reconstruct"
                });
                for (i, &id) in pass.images.iter().enumerate() {
                    let output = i + 1 == pass.images.len();
                    result.bind(batch, id, !output, output);
                }
                result
            }
        }
    }
    pub fn graphics(batch: &ComputeBatch, pass: &graphics::Pass) -> Self {
        let mut result = Self::new("graphics");
        result.bind(batch, pass.target, false, true);
        let mut geometry = std::collections::BTreeSet::new();
        for draw in &pass.draws {
            result.bytes += draw.geometry.profile_bytes(&mut geometry);
        }
        if pass.needs_upload() {
            result.bytes +=
                pass.draws.len() as u64 * std::mem::size_of::<graphics::InstanceData>() as u64;
        }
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
            let mut uniforms =
                super::super::compute::uniforms::immutable_uniforms(batch).peekable();
            for (index, res) in batch.resources().iter().enumerate() {
                if uniforms.next_if_eq(&index).is_some() {
                    continue;
                }
                let bytes = match res {
                    Resource::PersistentBuffer(upload) => upload.copies.iter().map(|c| c[2]).sum(),
                    _ => res.bytes().len() as u64,
                };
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

#[test]
fn packed_constants_are_not_transfer_commands() -> super::Result<()> {
    use crate::native::runtime::program::filter::{self, BasicFilter};
    let mut batch = ComputeBatch::new();
    let image = batch.texture_rgba8([2, 2], vec![0; 16])?;
    filter::encode(
        &mut batch,
        BasicFilter::Clear,
        crate::shared::filter_config::FilterConfig {
            width: 2,
            height: 2,
            region_width: 2,
            region_height: 2,
            ..Default::default()
        },
        None,
        None,
        image,
    )?;
    let setup = Footprint::transfers(&batch, true);
    // Clear stages the destination and a one-texel placeholder.
    assert_eq!(setup.bytes, 16 + 4);
    assert_eq!(setup.resources.len(), 2);
    let (_, uniform) = batch.passes()[0]
        .bindings
        .iter()
        .find(|(b, _)| b.kind == BindingKind::Uniform)
        .unwrap();
    let index = uniform.index();
    assert!(setup.resources.iter().all(|r| r.index != index));
    let bytes = batch.resources()[index].bytes().len() as u64;
    batch.readback(*uniform)?;
    assert_eq!(
        Footprint::transfers(&batch, true).bytes,
        setup.bytes + bytes
    );
    Ok(())
}
