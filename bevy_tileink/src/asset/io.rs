use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use std::{io::Cursor, path::Path};

const MAX_FILE: u64 = 512 * 1024 * 1024;
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ensure!(file.metadata()?.len() <= MAX_FILE, "asset exceeds 512 MiB");
    let mut bytes = Vec::new();
    use std::io::Read;
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_FILE, "asset exceeds 512 MiB");
    Ok(bytes)
}

// Resolve local resources relative to the selected model. Decode paths before
// canonicalizing to cover traversal via escaped separators or symlinks.
pub fn uri(dir: &super::cache::Files<'_>, uri: &str) -> Result<Vec<u8>> {
    if let Some(payload) = uri.strip_prefix("data:") {
        let (mime, data) = payload.split_once(',').context("invalid data URI")?;
        let decoded = percent_encoding::percent_decode_str(data).collect::<Vec<_>>();
        return if mime.ends_with(";base64") {
            Ok(STANDARD.decode(decoded)?)
        } else {
            Ok(decoded)
        };
    }
    let local = percent_encoding::percent_decode_str(uri).decode_utf8()?;
    ensure!(
        !local.starts_with(['/', '\\']) && !local.contains([':', '\\']),
        "expected relative asset URI"
    );
    dir.local(Path::new(local.as_ref()))
}
/// Decode linear floating-point radiance away from the UI thread. Avoid the
/// RGBA8 material path, which discards illumination above display white.
pub fn environment(path: &Path) -> Result<tileink::scene3d::pbr::EnvironmentMap> {
    let mut reader = ImageReader::new(Cursor::new(read(path)?)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(ImageFormat::Hdr | ImageFormat::OpenExr)
        ),
        "expected Radiance HDR or OpenEXR panorama"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let image = reader.decode()?.into_rgb32f();
    let size = [image.width(), image.height()];
    tileink::scene3d::pbr::EnvironmentMap::integrate(size, bytemuck::cast_slice(image.as_raw()))
        .map_err(|error| anyhow::anyhow!("{error}"))
}

pub fn image(bytes: &[u8]) -> Result<RgbaImage> {
    if bytes.starts_with(b"\xabKTX 20") || bytes.starts_with(b"sB") {
        return super::compression::texture(bytes);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)),
        "expected PNG or JPEG"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    Ok(reader.decode()?.into_rgba8())
}
pub fn buffers(
    g: &gltf::Gltf,
    dir: &super::cache::Files<'_>,
    expanded: Option<Vec<Vec<u8>>>,
) -> Result<Vec<Vec<u8>>> {
    use gltf::buffer::Source;
    let buffers = if let Some(data) = expanded {
        data
    } else {
        g.buffers()
            .map(|b| {
                let bytes = match b.source() {
                    Source::Bin => g.blob.as_ref().context("missing GLB BIN chunk")?.clone(),
                    Source::Uri(u) => uri(dir, u)?,
                };
                Ok(bytes)
            })
            .collect::<Result<Vec<_>>>()?
    };
    for b in g.buffers() {
        ensure!(
            buffers
                .get(b.index())
                .is_some_and(|bytes| bytes.len() >= b.length()),
            "short buffer {}",
            b.index()
        );
    }
    for view in g.views() {
        ensure!(
            view.offset()
                .checked_add(view.length())
                .is_some_and(|end| end <= view.buffer().length()),
            "buffer view out of bounds"
        );
    }
    // Validate byte ranges before handing them to gltf's slice-based readers.
    for a in g.accessors() {
        ensure!(
            a.count() > 0 && a.count() <= 16_777_216,
            "invalid accessor count"
        );
        if let Some(view) = a.view() {
            let stride = view.stride().unwrap_or(a.size());
            let end = (a.count() - 1)
                .checked_mul(stride)
                .and_then(|v| v.checked_add(a.size()))
                .and_then(|v| v.checked_add(a.offset()));
            ensure!(
                stride >= a.size() && end.is_some_and(|v| v <= view.length()),
                "accessor outside buffer view"
            );
        }
        if let Some(s) = a.sparse() {
            let indices = s.indices();
            let values = s.values();
            ensure!(
                s.count() > 0
                    && s.count() <= a.count()
                    && indices
                        .offset()
                        .checked_add(s.count() * indices.index_type().size())
                        .is_some_and(|v| v <= indices.view().length())
                    && values
                        .offset()
                        .checked_add(s.count() * a.size())
                        .is_some_and(|v| v <= values.view().length()),
                "invalid sparse accessor"
            );
        }
    }
    Ok(buffers)
}
