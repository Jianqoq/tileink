use super::abi::{Interface, Kind};
use std::io;

pub fn validate(text: &str, entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(text, entry, abi, false, false)
}
#[allow(
    dead_code,
    reason = "Shared compiler helpers expose different entry points in standalone tests and backend builds."
)] // Also reused by the runtime application-shader compiler.
pub fn validate_user(text: &str, entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(text, entry, abi, true, false)
}

#[allow(
    dead_code,
    reason = "Only native runtime libraries contain a ray-generation entry."
)]
pub fn validate_ray_generation(text: &str, entry: &str, abi: &Interface) -> io::Result<()> {
    validate_inner(text, entry, abi, true, true)
}

// DXC's lib_6_5 dump has no compute EntryFunctionName or NumThreads.
// Follow the library's actual entry and property references. Other nodes
// (resource metadata, type annotations) may contain the same integers.
fn ray_export(lines: &[&str], entry: &str) -> io::Result<()> {
    let node = |id: &str| {
        lines
            .iter()
            .find_map(|line| {
                line.strip_prefix(id)?
                    .strip_prefix(" = !{")?
                    .strip_suffix('}')
            })
            .ok_or_else(|| io::Error::other("missing DXIL library metadata"))
    };
    let mut entries = node("!dx.entryPoints")?.split(", ");
    let global = node(entries.next().unwrap_or_default())?;
    let mut export = None;
    let mut closest = false;
    for id in entries.by_ref() {
        let candidate = node(id)?;
        if entry == "sampling_hit" && candidate.contains("?ti_closest_vertex@@") && !closest {
            let props = node(candidate.rsplit_once(", ").unwrap_or_default().1)?;
            require(
                props.contains("i32 8, i32 10"),
                "expected triangle closest hit",
            )?;
            closest = true;
        } else {
            require(
                export.replace(candidate).is_none(),
                "unexpected shader export",
            )?;
        }
    }
    require(closest == (entry == "sampling_hit"), "missing hit stage")?;
    let export = export.unwrap_or_default();
    require(
        global.starts_with("null, !\"\", ") && entries.next().is_none(),
        "DXIL library exports",
    )?;
    // The pinned DXC exports void entry() using its C++ link name.
    let name = format!(r#""\01?{entry}@@YAXXZ""#);
    let props = export
        .strip_prefix(&format!("void ()* @{name}, !{name}, null, null, "))
        .ok_or_else(|| io::Error::other("DXIL ray-generation entry"))?;
    let tags: Vec<_> = node(props)?.split(", ").collect();
    // DXIL shader property 8 is ShaderKind, value 7 is RayGeneration.
    let (pairs, remainder) = tags.as_chunks::<2>();
    require(
        remainder.is_empty() && pairs.contains(&["i32 8", "i32 7"]),
        "DXIL ray-generation stage",
    )
}

fn validate_inner(
    text: &str,
    entry: &str,
    abi: &Interface,
    optional: bool,
    rays: bool,
) -> io::Result<()> {
    if optional {
        super::abi::validate_user(abi)?;
    } else {
        super::abi::validate(abi)?;
    }
    let lines: Vec<_> = text
        .lines()
        .map(|l| l.trim_start_matches(';').trim())
        .collect();
    if rays {
        require(abi.workgroup == [8, 8, 1], "DXIL ray-generation grid")?;
        ray_export(&lines, entry)?;
    } else {
        require(
            lines.contains(&format!("EntryFunctionName: {entry}").as_str()),
            "DXIL entry",
        )?;
        require(
            lines.contains(
                &format!(
                    "NumThreads=({},{},{})",
                    abi.workgroup[0], abi.workgroup[1], abi.workgroup[2]
                )
                .as_str(),
            ),
            "DXIL workgroup",
        )?;
    }
    let start = lines
        .iter()
        .position(|l| *l == "Resource Bindings:")
        .ok_or_else(|| io::Error::other("missing DXIL bindings"))?;
    let mut bindings = Vec::new();
    for line in &lines[start + 1..] {
        if line.starts_with("target datalayout") || (line.is_empty() && !bindings.is_empty()) {
            break;
        }
        if line.is_empty()
            || line.starts_with("Name ")
            || line.chars().all(|c| c == '-' || c.is_whitespace())
        {
            continue;
        }
        let tokens: Vec<_> = line.split_whitespace().collect();
        // Count every row, including arrays; filtering Count=1 would hide extra resources.
        require(tokens.len() == 7, "DXIL resource row")?;
        bindings.push(tokens);
    }
    let expected: Vec<_> = abi
        .resources_for(entry)?
        .into_iter()
        .filter(|(name, _)| !optional || bindings.iter().any(|b| b[0] == *name))
        .collect();
    if rays {
        require(
            expected.iter().any(|(_, r)| r.kind == Kind::Acceleration),
            "DXIL ray scene",
        )?;
    }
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
            "DXIL user shader output missing",
        )?;
    }
    for &(name, resource) in &expected {
        if resource.kind != Kind::Uniform {
            continue;
        }
        // Scope fields to their buffer, since different uniforms may reuse member names.
        let start = lines
            .iter()
            .position(|l| *l == format!("cbuffer {name}"))
            .ok_or_else(|| io::Error::other("DXIL uniform declaration"))?;
        let end = start
            + lines[start..]
                .iter()
                .position(|l| l.starts_with(&format!("}} {name};")) && l.contains("Size:"))
                .ok_or_else(|| io::Error::other("DXIL uniform end"))?;
        require(
            lines[end]
                .split_whitespace()
                .collect::<Vec<_>>()
                .ends_with(&["Size:", &resource.size.to_string()]),
            "DXIL uniform size",
        )?;
        for field in &resource.fields {
            let scalar = match field.scalar {
                super::abi::Scalar::U32 => "uint",
                super::abi::Scalar::I32 => "int",
                super::abi::Scalar::F32 => "float",
            };
            let ty = if field.lanes == 1 {
                scalar.to_owned()
            } else {
                format!("{scalar}4")
            };
            let prefix = format!("{ty} {};", field.name);
            let offset = lines[start..=end]
                .iter()
                .find(|l| l.starts_with(&prefix))
                .and_then(|l| l.split("Offset:").nth(1))
                .and_then(|v| v.trim().parse::<u32>().ok());
            require(offset == Some(field.offset), "DXIL uniform offset/type")?;
        }
    }
    require(bindings.len() == expected.len(), "DXIL resource count")?;
    for (name, resource) in expected {
        let (prefix, kind) = match resource.kind {
            Kind::Uniform => ("cb", ["cbuffer", "NA", "NA"]),
            Kind::Read => ("t", ["texture", "byte", "r/o"]),
            Kind::Acceleration => ("t", ["texture", "i32", "ras"]),
            Kind::Write if resource.size > 4 => {
                let declaration = format!("Resource bind info for {name}");
                let size = resource.size.to_string();
                require(
                    lines
                        .iter()
                        .position(|line| *line == declaration)
                        .is_some_and(|start| {
                            lines[start + 1..]
                                .iter()
                                .take_while(|line| !line.starts_with("Resource bind info for "))
                                .any(|line| {
                                    line.starts_with("} $Element;")
                                        && line
                                            .split_whitespace()
                                            .collect::<Vec<_>>()
                                            .ends_with(&["Size:", &size])
                                })
                        }),
                    "DXIL structured buffer stride",
                )?;
                ("u", ["UAV", "struct", "r/w"])
            }
            Kind::Write => ("u", ["UAV", "byte", "r/w"]),
            Kind::Texture | Kind::TextureTable => ("t", ["texture", "f32", "2d"]),
            Kind::TextureWrite
            | Kind::TextureWritePacked
            | Kind::TextureWriteScalar
            | Kind::TextureWriteRg16 => ("u", ["UAV", "f32", "2d"]),
            Kind::TextureArray => ("t", ["texture", "f32", "2darray"]),
            Kind::Sampler => ("s", ["sampler", "NA", "NA"]),
        };
        let register = format!("{prefix}{}", resource.binding);
        require(
            bindings.iter().any(|b| {
                b[0] == name
                    && b[6] == resource.count.to_string()
                    && b[5] == register
                    && b[1..4] == kind
            }),
            "DXIL register/space/type",
        )?;
    }
    Ok(())
}
fn require(condition: bool, message: &str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, message))
    }
}

#[test]
fn ray_generation_follows_the_exported_entry_properties() {
    let mut lines = [
        "!dx.entryPoints = !{!37, !39}",
        r#"!37 = !{null, !"", null, !4, !38}"#,
        r#"!39 = !{void ()* @"\01?sampling_step@@YAXXZ", !"\01?sampling_step@@YAXXZ", null, null, !40}"#,
        "!40 = !{i32 8, i32 7, i32 5, !41}",
        "!42 = !{i32 8, i32 7}",
    ];
    ray_export(&lines, "sampling_step").unwrap();
    assert!(ray_export(&lines, "other").is_err());
    for invalid in [
        "!40 = !{i32 8, i32 8}",
        "!40 = !{i32 1, i32 8, i32 7, i32 0}",
        "!40 = !{i32 8, i32 7, i32 5}",
        "!400 = !{i32 8, i32 7}",
    ] {
        lines[3] = invalid;
        assert!(ray_export(&lines, "sampling_step").is_err());
    }
    lines[3] = "!40 = !{i32 8, i32 7}";
    lines[0] = "!dx.entryPoints = !{!37, !39, !39}";
    assert!(ray_export(&lines, "sampling_step").is_err());
}
