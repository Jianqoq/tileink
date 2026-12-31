//! Reflection of the native integer-probe ABI, not a replacement for SPIR-V
//! validation. Numeric opcodes/decorations follow Khronos SPIRV-Headers.
use super::abi::{Interface, Kind};
use std::{collections::BTreeMap, io};

#[derive(Default)]
struct Reflection {
    names: BTreeMap<u32, String>,
    member_names: BTreeMap<(u32, u32), String>,
    decorations: BTreeMap<(u32, u32), Vec<u32>>,
    offsets: BTreeMap<(u32, u32), u32>,
    member_decorations: BTreeMap<(u32, u32, u32), Vec<u32>>,
    constants: BTreeMap<u32, u32>,
    types: BTreeMap<u32, (u32, Vec<u32>)>,
    variables: BTreeMap<u32, u32>,
    entries: Vec<(u32, String)>,
    groups: BTreeMap<u32, Vec<u32>>,
}

pub fn validate(bytes: &[u8], entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(bytes, entry, abi, false, false)
}
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)] // Also reused by the runtime application-shader compiler.
pub fn validate_user(bytes: &[u8], entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(bytes, entry, abi, true, false)
}
// A Vulkan 1.2 ray-query library uses SPIR-V 1.5 StorageBuffer + Block.
// It has a launch grid rather than a LocalSize execution mode.
#[allow(
    dead_code,
    reason = "Only the Vulkan runtime compiles ray generation libraries"
)]
pub fn validate_ray_generation(bytes: &[u8], entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(bytes, entry, abi, true, true)
}
fn validate_inner(
    bytes: &[u8],
    entry: &str,
    abi: &Interface,
    optional: bool,
    raygen: bool,
) -> io::Result<()> {
    if optional {
        super::abi::validate_user(abi)?;
    } else {
        super::abi::validate(abi)?;
    }
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect();
    require(
        bytes.len().is_multiple_of(4) && words.len() >= 5 && words[0] == 0x0723_0203,
        "SPIR-V header",
    )?;
    let mut r = Reflection::default();
    let mut cursor = 5;
    let hit_module = raygen && entry == "sampling_hit";
    let mut hit = false;
    let mut marker = false;
    while cursor < words.len() {
        let count = (words[cursor] >> 16) as usize;
        let opcode = words[cursor] & 65535;
        require(
            count > 0 && count <= words.len() - cursor,
            "SPIR-V instruction length",
        )?;
        let args = &words[cursor + 1..cursor + count];
        match (opcode, args) {
            (5, [id, name @ ..]) => {
                r.names.insert(*id, string(name)?);
            }
            (6, [id, member, name @ ..]) => {
                r.member_names.insert((*id, *member), string(name)?);
            }
            (15, [5316, _, name @ ..]) if hit_module => {
                require(
                    !hit && string(name)? == "ti_closest_vertex",
                    "closest-hit export",
                )?;
                hit = true;
            }
            (4445, _) if hit_module && !marker => marker = true,
            (15, [model, id, name @ ..]) => {
                require(
                    *model == if raygen { 5313 } else { 5 },
                    "SPIR-V execution model",
                )?;
                r.entries.push((*id, string(name)?));
            }
            // OpTraceRayKHR and OpExecuteCallableKHR require additional
            // records. The inline-only layout has no such tables.
            (4445 | 4446, _) if raygen => return Err(invalid("unexpected ray shader invocation")),
            (16, [id, 17, group @ ..]) => {
                r.groups.insert(*id, group.to_vec());
            }
            (71, [id, decoration, value @ ..]) => {
                r.decorations.insert((*id, *decoration), value.to_vec());
            }
            (72, [id, member, 35, offset]) => {
                r.offsets.insert((*id, *member), *offset);
            }
            (72, [id, member, decoration, value @ ..]) => {
                r.member_decorations
                    .insert((*id, *member, *decoration), value.to_vec());
            }
            (21 | 22 | 23 | 24 | 25 | 26 | 28 | 29 | 30 | 32 | 5341, [id, value @ ..]) => {
                r.types.insert(*id, (opcode, value.to_vec()));
            }
            (43, [_ty, id, value]) => {
                r.constants.insert(*id, *value);
            }
            (59, [ty, id, _storage]) => {
                r.variables.insert(*id, *ty);
            }
            _ => (),
        }
        cursor += count;
    }
    require(
        (!hit_module || (hit && marker)) && r.entries.len() == 1 && r.entries[0].1 == entry,
        "SPIR-V entry",
    )?;
    if raygen {
        require(
            r.groups.is_empty() && abi.workgroup == [8, 8, 1],
            "SPIR-V ray generation grid",
        )?;
    } else {
        require(
            r.groups.get(&r.entries[0].0).map(Vec::as_slice) == Some(abi.workgroup.as_slice()),
            "SPIR-V workgroup",
        )?;
    }
    let expected: Vec<_> = abi
        .resources_for(entry)?
        .into_iter()
        .filter(|(name, _)| {
            !optional
                || r.names
                    .iter()
                    .any(|(id, n)| n == name && r.decorations.contains_key(&(*id, 33)))
        })
        .collect();
    if optional {
        require(
            abi.resources_for(entry)?
                .iter()
                .filter(|(_, r)| {
                    matches!(
                        r.kind,
                        Kind::Write
                            | Kind::TextureWrite
                            | Kind::TextureWritePacked
                            | Kind::TextureWriteScalar
                            | Kind::TextureWriteRg16
                    )
                })
                .all(|(name, _)| expected.iter().any(|(active, _)| active == name)),
            "SPIR-V user shader output missing",
        )?;
    }
    require(
        r.decorations.keys().filter(|(_, dec)| *dec == 33).count() == expected.len(),
        "SPIR-V binding count",
    )?;
    for &(name, resource) in &expected {
        let binding = resource.binding;
        let id = *r
            .names
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .ok_or_else(|| invalid("SPIR-V resource name"))?
            .0;

        require(
            r.decorations.get(&(id, 33)).map(Vec::as_slice) == Some(&[binding])
                && r.decorations.get(&(id, 34)).map(Vec::as_slice) == Some(&[0]),
            "SPIR-V binding/set",
        )?;
        let pointer = *r
            .variables
            .get(&id)
            .ok_or_else(|| invalid("SPIR-V resource variable"))?;
        let (op, args) = r
            .types
            .get(&pointer)
            .ok_or_else(|| invalid("SPIR-V pointer type"))?;
        if resource.kind == Kind::Acceleration {
            require(
                *op == 32
                    && args.len() == 2
                    && args[0] == 0
                    && r.types
                        .get(&args[1])
                        .is_some_and(|ty| ty.0 == 5341 && ty.1.is_empty()),
                "SPIR-V acceleration structure",
            )?;
            continue;
        }
        if resource.kind == Kind::Sampler {
            require(
                *op == 32 && args.len() == 2 && args[0] == 0,
                "SPIR-V sampler pointer",
            )?;
            require(
                r.types
                    .get(&args[1])
                    .is_some_and(|ty| ty.0 == 26 && ty.1.is_empty()),
                "SPIR-V sampler type",
            )?;
            continue;
        }
        let descriptor_type = |ty| -> io::Result<u32> {
            if resource.count == 1 && resource.kind != Kind::TextureTable {
                return Ok(ty);
            }
            let array = r
                .types
                .get(&ty)
                .ok_or_else(|| invalid("SPIR-V descriptor array"))?;
            require(
                array.0 == 28 && array.1.len() == 2,
                "SPIR-V descriptor array type",
            )?;
            require(
                r.constants.get(&array.1[1]) == Some(&resource.count),
                "SPIR-V descriptor array count",
            )?;
            Ok(array.1[0])
        };
        if matches!(
            resource.kind,
            Kind::Texture
                | Kind::TextureWrite
                | Kind::TextureWritePacked
                | Kind::TextureWriteScalar
                | Kind::TextureWriteRg16
                | Kind::TextureArray
                | Kind::TextureTable
        ) {
            require(
                *op == 32 && args.len() == 2 && args[0] == 0,
                "SPIR-V image pointer",
            )?;
            let image_type = descriptor_type(args[1])?;
            let image = r
                .types
                .get(&image_type)
                .ok_or_else(|| invalid("SPIR-V image type"))?;
            require(
                image.0 == 25
                    && image.1.len() == 7
                    && image.1[1..]
                        == if resource.kind == Kind::TextureWritePacked {
                            [1, 2, 0, 0, 2, 11] // SpvImageFormatRgb10A2
                        } else if resource.kind == Kind::TextureWriteScalar {
                            [1, 2, 0, 0, 2, 3] // SpvImageFormatR32f
                        } else if resource.kind == Kind::TextureWriteRg16 {
                            [1, 2, 0, 0, 2, 7] // SpvImageFormatRg16f
                        } else if resource.kind == Kind::TextureWrite {
                            [
                                1,
                                2,
                                0,
                                0,
                                2,
                                match resource.size {
                                    4 => 4,
                                    8 => 2,
                                    16 => 1,
                                    _ => return Err(invalid("SPIR-V storage image format")),
                                },
                            ]
                        } else {
                            [
                                1,
                                2,
                                u32::from(resource.kind == Kind::TextureArray),
                                0,
                                1,
                                0,
                            ]
                        },
                "SPIR-V sampled 2D image",
            )?;
            require(
                r.types
                    .get(&image.1[0])
                    .is_some_and(|ty| ty.0 == 22 && ty.1 == [32]),
                "SPIR-V sampled float32",
            )?;
            continue;
        }
        let storage = if raygen && resource.kind != Kind::Uniform {
            12
        } else {
            2
        };
        require(
            *op == 32 && args.len() == 2 && args[0] == storage,
            "SPIR-V buffer storage pointer",
        )?;
        let structure = descriptor_type(args[1])?;
        let (op, members) = r
            .types
            .get(&structure)
            .ok_or_else(|| invalid("SPIR-V resource structure"))?;
        require(*op == 30, "SPIR-V resource structure")?;
        if resource.kind == Kind::Uniform {
            if optional && resource.fields.is_empty() {
                require(
                    r.decorations.contains_key(&(structure, 2))
                        && uniform::size(&r, structure, None, 0)? == resource.size,
                    "SPIR-V raw uniform size",
                )?;
                continue;
            }
            require(
                members.len() == resource.fields.len()
                    && r.decorations.contains_key(&(structure, 2)),
                "SPIR-V uniform block",
            )?;
            for (index, field) in resource.fields.iter().enumerate() {
                require(
                    r.offsets.get(&(structure, index as u32)) == Some(&field.offset)
                        && r.member_names
                            .get(&(structure, index as u32))
                            .map(String::as_str)
                            == Some(field.name.as_str()),
                    "SPIR-V uniform field layout",
                )?;
                let ty = r
                    .types
                    .get(&members[index])
                    .ok_or_else(|| invalid("SPIR-V uniform field type"))?;
                if field.lanes == 1 {
                    require(is_scalar(ty, field.scalar), "SPIR-V scalar parameter")?;
                } else {
                    require(
                        ty.0 == 23
                            && ty.1.len() == 2
                            && ty.1[1] == field.lanes
                            && r.types
                                .get(&ty.1[0])
                                .is_some_and(|ty| is_scalar(ty, field.scalar)),
                        "SPIR-V vector parameter",
                    )?;
                }
            }
        } else {
            require(
                members.len() == 1
                    && r.offsets.get(&(structure, 0)) == Some(&0)
                    && r.decorations
                        .contains_key(&(structure, if raygen { 2 } else { 3 })),
                "SPIR-V byte buffer block",
            )?;
            // DXC uses the same BufferBlock/uint-array layout for ByteAddressBuffer
            // and RWByteAddressBuffer. Only NonWritable proves a read binding;
            // writable bindings may legitimately be optimized to read-only.
            if resource.kind == Kind::Read {
                require(
                    r.decorations.contains_key(&(id, 24))
                        || r.member_decorations.contains_key(&(structure, 0, 24)),
                    "SPIR-V read-only byte buffer",
                )?;
            }
            let array = members[0];
            let ty = r
                .types
                .get(&array)
                .ok_or_else(|| invalid("SPIR-V byte buffer array"))?;
            require(ty.0 == 29 && ty.1.len() == 1, "SPIR-V storage array")?;
            let elem = r
                .types
                .get(&ty.1[0])
                .ok_or_else(|| invalid("SPIR-V storage element"))?;
            let stride = if resource.kind == Kind::Write && resource.size > 4 {
                resource.size
            } else if is_uint(elem) {
                4
            } else {
                // Runtime UAVs can address uint2/uint4 rows. Require their exact
                // packed stride. Built-in shaders and raw SRVs stay scalar.
                require(
                    optional
                        && resource.kind == Kind::Write
                        && elem.0 == 23
                        && elem.1.len() == 2
                        && matches!(elem.1[1], 2 | 4)
                        && r.types.get(&elem.1[0]).is_some_and(is_uint),
                    "SPIR-V byte buffer uint array",
                )?;
                elem.1[1] * 4
            };
            require(
                r.decorations.get(&(array, 6)).map(Vec::as_slice) == Some(&[stride]),
                "SPIR-V byte buffer stride",
            )?;
        }
    }
    Ok(())
}

#[path = "spirv/uniform.rs"]
mod uniform;

fn is_scalar(ty: &(u32, Vec<u32>), scalar: super::abi::Scalar) -> bool {
    match scalar {
        super::abi::Scalar::U32 => is_uint(ty),
        super::abi::Scalar::I32 => ty.0 == 21 && ty.1 == [32, 1],
        super::abi::Scalar::F32 => ty.0 == 22 && ty.1 == [32],
    }
}

fn is_uint(ty: &(u32, Vec<u32>)) -> bool {
    ty.0 == 21 && ty.1 == [32, 0]
}
fn require(condition: bool, message: &str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(invalid(message))
    }
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn string(words: &[u32]) -> io::Result<String> {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let end = bytes
        .iter()
        .position(|b| *b == 0)
        .ok_or_else(|| invalid("SPIR-V string terminator"))?;
    String::from_utf8(bytes[..end].to_vec()).map_err(|_| invalid("SPIR-V UTF-8 name"))
}
