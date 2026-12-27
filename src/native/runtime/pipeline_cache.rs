//! Opaque driver pipeline data is distinct from portable DXIL/SPIR-V artifacts.
//! Driver/API/device identity and the shader+layout contract are part of its key.
use super::shader_cache::{CacheKey, ShaderCache};
use std::io;

pub fn load_or_create_for_layout(
    identity: &[u8],
    shader_key: &str,
    layout: &[u8],
    accept: impl FnOnce(&[u8]) -> io::Result<bool>,
    create: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<bool> {
    let root = super::cache_directory::pipeline_directory();
    let key = CacheKey::new(&[layout, identity, shader_key.as_bytes()]);
    let result = ShaderCache::new(root).get_or_compile(&key, accept, create)?;
    Ok(result.hit)
}
