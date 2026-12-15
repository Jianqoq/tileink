//! Capture real bindings at submission. No image contents, owning handles,
//! or extra GPU readback are needed for the dependency graph.
use super::{PassResources, ResourceKey};
use crate::native::{
    runtime::compute::{Command, ComputeBatch, Resource},
    shaders::BindingKind as Kind,
};

// NGX writes the final color. NRD writes the enabled shadow, diffuse
// and specular outputs, in image order rather than effect-bit order.
const fn reconstruction_writes(ngx: bool, mask: u32) -> [bool; 3] {
    if ngx {
        [false, false, true]
    } else {
        [mask & 1 != 0, mask & 4 != 0, mask & 2 != 0]
    }
}
impl PassResources {
    pub(super) fn capture(batch: &ComputeBatch) -> Self {
        let mut sample = Self::default();
        let mut write = vec![false; batch.resources().len()];
        for p in batch.passes() {
            for (binding, id) in &p.bindings {
                if matches!(
                    binding.kind,
                    Kind::TextureWrite | Kind::TextureReadWrite | Kind::Write
                ) {
                    write[id.index()] = true;
                }
            }
        }
        for command in batch.commands() {
            if let Command::CopyTexture(c) = command {
                write[c.destination.index()] = true;
            }
        }
        if let Some(pass) = &batch.graphics {
            for target in pass.targets() {
                write[target.index()] = true;
            }
        }
        if let Some(reconstruction) = &batch.reconstruction {
            let session = &reconstruction.session;
            let writes = reconstruction_writes(session.single_output(), session.mask);
            for (id, active) in reconstruction.images[6..].iter().zip(writes) {
                write[id.index()] |= active;
            }
        }
        for (index, item) in batch.resources().iter().enumerate() {
            let bytes = item.byte_len() as u64;
            sample.uploads += item.bytes().len() as u64;
            let key = match item {
                Resource::Texture(t) => {
                    sample.images += bytes;
                    t.persistent
                        .as_ref()
                        .map(|tex| ResourceKey(true, tex.allocation_id()))
                }
                Resource::PersistentBuffer(b) => {
                    sample.buffers += bytes;
                    write[index] |= !b.bytes.is_empty();
                    Some(ResourceKey(
                        false,
                        std::rc::Rc::as_ptr(&b.buffer.state) as usize as u64,
                    ))
                }
                Resource::Scratch(_) | Resource::Buffer(_) => {
                    sample.buffers += bytes;
                    None
                }
                _ => continue,
            };
            if let Some(key) = key {
                // Include write-after-write hazards. Multiple passes may
                // partially update the same persistent destination.
                sample.reads.push(key);
                if write[index] {
                    sample.writes.push(key);
                }
            } else {
                sample.transient += bytes;
            }
        }
        sample
    }
}
#[test]
fn captures_real_copy_edges_and_transient_bytes() -> Result<(), Box<dyn std::error::Error>> {
    use crate::native::runtime::compute::TextureCopy;
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let a = ctx.create_texture(2, 2)?;
    let b = ctx.create_texture(2, 2)?;
    a.upload_rgba8(vec![0; 16])?.wait()?;
    b.upload_rgba8(vec![0; 16])?.wait()?;
    let mut batch = ComputeBatch::new();
    let source = batch.import_texture(&a)?;
    let destination = batch.import_texture(&b)?;
    batch.buffer(vec![1; 16])?;
    batch.copy_texture(TextureCopy {
        source,
        destination,
        source_origin: [0; 3],
        destination_origin: [0; 3],
        extent: [2, 2, 1],
    })?;
    let sample = PassResources::capture(&batch);
    assert_eq!(
        (
            sample.images,
            sample.buffers,
            sample.transient,
            sample.uploads
        ),
        (32, 16, 16, 16)
    );
    assert_eq!(sample.writes, [ResourceKey(true, b.allocation_id())]);
    assert!(sample.reads.contains(&ResourceKey(true, a.allocation_id())));
    Ok(())
}

#[test]
fn reconstruction_writes_only_active_outputs() {
    for (mask, slots) in [
        (1, [true, false, false]),
        (2, [false, false, true]),
        (4, [false, true, false]),
        (7, [true; 3]),
    ] {
        assert_eq!(reconstruction_writes(false, mask), slots);
        assert_eq!(reconstruction_writes(true, mask), [false, false, true]);
    }
}
