//! Upload transport records once. Edge offsets and proposal keys stay
//! integer, including surface identifiers larger than the f32 mantissa.
use super::{Frame, Proposal, Result, invalid};

pub(super) fn pack(input: &Frame) -> Result<Vec<u8>> {
    let n = input.pixels.len();
    let mut records = 4 * n;
    for p in &input.pixels {
        records += 2 * p.paths.len()
            + p.proposals.len()
            + 3 * p
                .paths
                .iter()
                .flatten()
                .map(|x| x.edges.len())
                .sum::<usize>();
        if records > u32::MAX as usize / 16 {
            return invalid("ReSTIR data exceeds shader address space");
        }
    }
    let mut data = Vec::<u8>::with_capacity(records * 16);
    let mut push = |row: [u32; 4]| data.extend_from_slice(bytemuck::bytes_of(&row));
    let mut cursor = (4 * n) as u32;
    for p in &input.pixels {
        let [a, b, c] = p.surface.normal;
        push([a, b, c, p.surface.depth].map(f32::to_bits));
        // SPIR-V ordered comparisons can report NaN != x as false. Use an
        // off-screen coordinate for invalid flow and encode availability apart.
        let finite = |m: [f32; 2]| {
            if m.iter().all(|v| v.is_finite()) {
                m
            } else {
                [-33_554_432.; 2]
            }
        };
        let [x, y] = finite(p.motion);
        let [u, v] = finite(p.alternate.unwrap_or(p.motion));
        push([x, y, u, v].map(f32::to_bits));
        let draws = cursor + 2 * p.paths.len() as u32;
        push([p.surface.id, cursor, draws, p.proposals.len() as u32]);
        push([
            p.primary_footprint.to_bits(),
            u32::from([x, y] != [u, v]),
            0,
            0,
        ]);
        cursor = draws + p.proposals.len() as u32;
    }
    for p in &input.pixels {
        for v in &p.paths {
            if let Some(path) = v {
                let [r, g, b] = path.rgb;
                push([r, g, b, path.visibility].map(f32::to_bits));
                push([
                    path.topology,
                    path.endpoint as u32,
                    path.edges.len() as u32,
                    cursor,
                ]);
                cursor += 3 * path.edges.len() as u32;
            } else {
                push([0; 4]);
                push([0; 4]);
            }
        }
        for &proposal in &p.proposals {
            push(match proposal {
                Proposal::Draw { key, pdf } => [key + 1, pdf.to_bits(), 0, 0],
                Proposal::Terminated => [0; 4],
            });
        }
    }
    for path in input.pixels.iter().flat_map(|p| p.paths.iter().flatten()) {
        for e in &path.edges {
            push(
                [
                    e.distance_squared,
                    e.cosines[0],
                    e.cosines[1],
                    e.continuation_pdf,
                ]
                .map(f32::to_bits),
            );
            push([e.pdf[0], e.pdf[1], e.roughness[0], e.roughness[1]].map(f32::to_bits));
            push([u32::from(e.diffuse), 0, 0, 0]);
        }
    }
    debug_assert_eq!(data.len(), records * 16);
    Ok(data)
}
