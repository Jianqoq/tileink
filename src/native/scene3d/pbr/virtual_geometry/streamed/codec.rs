//! Keep triangle links and complete vertex records in independent delta
//! streams. Adjacent normals and UVs are correlated with the same attribute
//! of the next vertex, not with the other fields of the same vertex.
//! The GPU layout and all floating point bits remain unchanged.
use super::{Payload, Result, invalid};
type Texel = [f32; 4];
const STRIDE: usize = 6;
pub(super) fn pack(data: &[Texel], links: usize) -> Result<Payload> {
    let (tri, body) = data.split_at(links);
    let (vertices, tail) = body.as_chunks::<STRIDE>();
    if !tail.is_empty() || tri.is_empty() || vertices.is_empty() {
        return Err(invalid("invalid page layout"));
    }
    let a = meshopt::encode_vertex_buffer(tri).map_err(|e| invalid(&e.to_string()))?;
    let b = meshopt::encode_vertex_buffer(vertices).map_err(|e| invalid(&e.to_string()))?;
    let mut out = Vec::with_capacity(8 + a.len() + b.len());
    for n in [links, a.len()] {
        out.extend_from_slice(
            &u32::try_from(n)
                .map_err(|_| invalid("oversized page"))?
                .to_le_bytes(),
        );
    }
    out.extend_from_slice(&a);
    out.extend_from_slice(&b);
    Ok(Payload::Memory(out))
}
pub(super) fn unpack(data: &[u8], len: usize) -> std::io::Result<Vec<Texel>> {
    use std::io::{Error, ErrorKind};
    let invalid = || Error::new(ErrorKind::InvalidData, "invalid compressed page");
    let (h, data) = data.split_at_checked(8).ok_or_else(invalid)?;
    let n = u32::from_le_bytes(h[..4].try_into().map_err(|_| invalid())?) as usize;
    let bytes = u32::from_le_bytes(h[4..].try_into().map_err(|_| invalid())?) as usize;
    if n == 0 || n >= len || !(len - n).is_multiple_of(STRIDE) || bytes == 0 || bytes >= data.len()
    {
        return Err(invalid());
    }
    let (a, b) = data.split_at(bytes);
    let mut out = meshopt::decode_vertex_buffer::<Texel>(a, n).map_err(|_| invalid())?;
    let vertices = meshopt::decode_vertex_buffer::<[Texel; STRIDE]>(b, (len - n) / STRIDE)
        .map_err(|_| invalid())?;
    out.extend_from_slice(vertices.as_flattened());
    Ok(out)
}
#[test]
fn split_streams_preserve_signed_uvs_and_reject_truncation() {
    let input: Vec<Texel> = (0..129).map(|i| [i as f32, -0., -7.25, 0.5]).collect();
    let packed = pack(&input, 3).unwrap();
    let bytes = packed.bytes().unwrap();
    let out = unpack(&bytes, input.len()).unwrap();
    assert_eq!(
        bytemuck::cast_slice::<_, u32>(&input),
        bytemuck::cast_slice::<_, u32>(&out)
    );
    assert!(unpack(&bytes[..bytes.len() - 1], input.len()).is_err());
    assert!(unpack(&bytes, 128).is_err());
    assert!(unpack(&[0; 8], 1).is_err());
}
