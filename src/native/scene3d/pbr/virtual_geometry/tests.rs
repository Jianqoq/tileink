use super::*;

pub(super) fn grid(n: u32) -> (Vec<Vertex>, Vec<u32>) {
    let vertices = (0..=n)
        .flat_map(|y| {
            (0..=n).map(move |x| Vertex {
                position: [
                    2. * x as f32 / n as f32 - 1.,
                    2. * y as f32 / n as f32 - 1.,
                    0.,
                ],
                normal: [0., 0., 1.],
                uv: [0., 0.],
            })
        })
        .collect();
    let indices = (0..n)
        .flat_map(|y| {
            (0..n).flat_map(move |x| {
                let a = y * (n + 1) + x;
                [a, a + 1, a + n + 1, a + 1, a + n + 2, a + n + 1]
            })
        })
        .collect();
    (vertices, indices)
}

#[test]
fn mega_geometry_layout_caps_every_level_and_regroups_leaves() {
    use crate::native::scene3d::MegaGeometrySettings;
    use rustc_hash::FxHashSet;
    let (v, i) = grid(24);
    let a = vec![Attributes::default(); v.len()];
    let mut page_counts = Vec::new();
    for (triangles, vertices, group_size) in [
        (1, 3, 2),
        (7, 11, 3),
        (64, 32, 4),
        (64, 32, 64),
        (256, 256, 32),
    ] {
        let settings = MegaGeometrySettings {
            cluster_triangles: triangles,
            cluster_vertices: vertices,
            cluster_group_size: group_size,
            ..Default::default()
        };
        let tree = build::hierarchy(&v, &i, &a, settings).unwrap();
        let mut leaf_indices = 0;
        for node in &tree {
            for c in &node.clusters {
                let ids = &node.indices[c.first as usize..(c.first + c.count) as usize];
                assert!(c.count > 0 && c.count <= triangles * 3);
                assert!(ids.iter().collect::<FxHashSet<_>>().len() <= vertices as usize);
                if c.finer.is_none() {
                    leaf_indices += ids.len();
                }
            }
        }
        assert_eq!(leaf_indices, i.len());
        page_counts.push(
            tree.iter()
                .filter(|n| n.clusters[0].finer.is_none())
                .count(),
        );
    }
    assert!(page_counts[2] > page_counts[3]);
}

#[test]
fn regrouped_surfaces_preserve_boundaries_and_cover_every_leaf() {
    let (v, i) = grid(160);
    let tree = build::hierarchy(
        &v,
        &i,
        &vec![Attributes::default(); v.len()],
        Default::default(),
    )
    .unwrap();
    let mut leaves = Vec::new();
    let mut outputs = vec![Vec::new(); tree.len()];
    let mut consumers = vec![0; tree.len()];
    for (id, node) in tree.iter().enumerate() {
        let mut end = 0;
        for span in node.spans() {
            if let Some(child) = span[0].finer {
                assert!(child < id);
                assert!(tree[child].error < node.error || node.parents == 0);
                consumers[child] += 1;
            }
            for c in span {
                assert_eq!(c.first, end);
                assert!(c.count > 0 && c.count <= 384 && c.count % 3 == 0);
                end += c.count;
                let ids = &node.indices[c.first as usize..end as usize];
                for tri in ids.as_chunks::<3>().0 {
                    let [a, b, c] = tri
                        .map(|index| glam::Vec3::from_array(v[index as usize].position).as_dvec3());
                    let normal = (b - a).cross(c - a);
                    assert!(
                        normal.z >= 0.,
                        "inverted triangle on page {id} {tri:?} {normal:?}"
                    );
                }
                if let Some(finer) = c.finer {
                    outputs[finer].extend_from_slice(ids);
                } else {
                    leaves.extend_from_slice(ids);
                }
            }
        }
        assert_eq!(end as usize, node.indices.len());
    }
    // A page tree that keeps every old group intact must fail this check.
    assert!(consumers.iter().any(|&count| count > 1));
    let sorted = |ids: &[u32]| {
        let mut triangles = ids.as_chunks::<3>().0.to_vec();
        for t in &mut triangles {
            if t[1] < t[0] && t[1] < t[2] {
                t.rotate_left(1);
            } else if t[2] < t[0] && t[2] < t[1] {
                t.rotate_left(2);
            }
        }
        triangles.sort_unstable();
        triangles
    };
    assert_eq!(sorted(&leaves), sorted(&i));
    for (id, node) in tree.iter().enumerate() {
        assert_eq!(node.parents, consumers[id]);
        if node.parents == 0 {
            continue;
        }
        assert!(!outputs[id].is_empty());
        let mut edges = std::collections::HashSet::new();
        for indices in [&node.indices, &outputs[id]] {
            for tri in indices.as_chunks::<3>().0 {
                for j in 0..3 {
                    let (a, b) = (tri[j], tri[(j + 1) % 3]);
                    let e = (a.min(b), a.max(b));
                    if !edges.insert(e) {
                        edges.remove(&e);
                    }
                }
            }
        }
        assert!(edges.is_empty(), "cross-page boundary changed");
    }
}

#[test]
fn disconnected_and_degenerate_components_terminate_without_loss() {
    let (v, _) = grid(8);
    let i = vec![0u32; 3 * 4096];
    let tree = build::hierarchy(
        &v,
        &i,
        &vec![Attributes::default(); v.len()],
        Default::default(),
    )
    .unwrap();
    assert!(tree.iter().all(|node| node.parents == 0));
    assert_eq!(
        tree.iter().map(|node| node.indices.len()).sum::<usize>(),
        i.len()
    );
}

#[test]
fn gpu_page_cut_selects_exactly_one_level_and_respects_depth_holes()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::native::runtime::{
        compute::ComputeBatch, program_shader::pipeline::record_bindings,
    };
    let ctx = crate::scene3d::lifetime_tests::context()?;
    for (size, radius, threshold, hole, expected) in [
        ([64u32, 64], 0.01f32, 1., true, [3, 0]),
        ([64, 64], 0.01, 0.8, true, [0, 3]),
        ([64, 64], 0.01, 1., false, [0, 0]),
        // A large cluster spans more than four of the original 16 px cells.
        // Both levels must propagate even a single uncovered sample.
        ([385, 321], 0.34, 1., false, [0, 0]),
        ([385, 321], 0.34, 1., true, [0, 3]),
        ([1024, 768], 0.55, 1., false, [0, 0]),
        ([1024, 768], 0.55, 1., true, [0, 3]),
        // Off-screen padding at a partial tile is conservatively empty.
        ([385, 321], 1., 1., false, [0, 3]),
    ] {
        let [w, h] = size;
        let graph = super::super::indirect::pipeline::build(1, true, size, true, true, 1)?;
        let low = [-radius, -radius, 0.6, 0.02];
        let high = [radius, radius, 0.7, 0.];
        let mut params = vec![[w as f32, h as f32, threshold, f32::from_bits(2)]];
        let mut clusters = Vec::new();
        for page in 0..2 {
            params.extend(Mat4::IDENTITY.to_cols_array_2d());
            for i in 0..2 {
                if page == i {
                    params.extend([low, high]);
                } else {
                    params.extend([[0.; 4]; 2]);
                }
            }
            let mut a = low.map(f32::to_bits);
            a[3] = page * 3;
            let mut b = high.map(f32::to_bits);
            b[3] = 3;
            clusters.extend([a, b, [0, 0, 0, page], [0, 0, 0, page + 1]]);
        }
        let mut z = vec![0u8; (w * h * 4) as usize];
        for px in z.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        if hole {
            z[((h / 2 * w + w / 2) * 4 + 3) as usize] = 0;
        }
        let mut batch = ComputeBatch::new();
        let input = batch.buffer(bytemuck::cast_slice(&clusters).to_vec())?;
        let output = batch.scratch(40)?;
        let args = batch.buffer(bytemuck::cast_slice(&params).to_vec())?;
        let depth = batch.texture_rgba8(size, z)?;
        let hierarchy = batch.scratch(super::super::indirect::pipeline::hierarchy_bytes(size))?;
        let flags = batch.buffer(vec![0; 8])?;
        record_bindings(
            &mut batch,
            &graph,
            &[input, output, args, depth, hierarchy, flags],
        )?;
        batch.readback(output)?;
        batch.readback(flags)?;
        let data = ctx.submit_compute(&batch)?.readback()?;
        let words: Vec<_> = data[0]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        assert_eq!(
            [words[0], words[5]],
            expected,
            "{size:?} {radius} hole={hole}"
        );
        assert_eq!(words[7], 3);
        assert_eq!([data[1][0], data[1][4]], expected.map(|v| u8::from(v > 0)));
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn repeated_frames_share_residency_and_budget_pressure_keeps_the_parent() -> Result<(), NativeError>
{
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(100);
    let attrs = vec![Attributes::default(); v.len()];
    for budget in [0, 16 * 1024 * 1024] {
        let mesh = Mesh::virtualized_with_budget(&ctx, &v, &i, &attrs, budget)?;
        let tree = mesh.pages.as_ref().unwrap();
        let mut settled = false;
        for serial in 1..=128 {
            let mut stats = SceneStats::default();
            for _ in 0..2 {
                let pages =
                    tree.request(&ctx, Mat4::IDENTITY, [1024; 2], 1e-8, serial, &mut stats)?;
                assert!(!pages.is_empty());
                for p in pages {
                    for (probe, time) in p.spans.into_iter().filter_map(|s| s.probe) {
                        probe.accept(time, true);
                    }
                }
            }
            assert_eq!(tree.cache.borrow().tick, serial);
            assert_eq!(stats.compressed_page_bytes, tree.store.compressed as u64);
            if budget == 0 {
                assert!(stats.page_fallbacks > 0);
                break;
            }
            if stats.page_fallbacks == 0 {
                settled = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if budget != 0 {
            assert!(settled);
            // Briefly turn away and return. Roomy caches should not issue
            // another upload for pages already resident in the same device.
            for serial in 130..150 {
                tree.request(
                    &ctx,
                    Mat4::from_translation(glam::Vec3::X * 10.),
                    [1024; 2],
                    1e-8,
                    serial,
                    &mut SceneStats::default(),
                )?;
            }
            let mut stats = SceneStats::default();
            tree.request(&ctx, Mat4::IDENTITY, [1024; 2], 1e-8, 150, &mut stats)?;
            assert_eq!(stats.page_fallbacks, 0);
            assert_eq!(stats.page_upload_bytes, 0);
        }
    }
    Ok(())
}

#[test]
fn flat_detail_survives_the_same_triangle_budget() {
    let (mut vertices, indices) = grid(32);
    let mut attrs = vec![Attributes::default(); vertices.len()];
    let original = (0..vertices.len() as u32).collect::<Vec<_>>();
    let collapse = |v: &[Vertex], a: &[Attributes]| {
        let view = meshopt::VertexDataAdapter::new(bytemuck::cast_slice(v), size_of::<Vertex>(), 0)
            .unwrap();
        attributes::reduce(&indices, &view, v, a, &original, 1., &mut 0.)
    };
    // The maximum error of the whole hierarchy is not comparable: a
    // sharp feature may stop a group before that last level even exists.
    // Instead give an otherwise discarded interior vertex a sharp signal.
    let flat = collapse(&vertices, &attrs);
    let peak = (0..vertices.len())
        .find(|&i| !flat.contains(&(i as u32)))
        .unwrap();
    for channel in 0..6 {
        let mut v = vertices[peak];
        let mut a = attrs[peak];
        match channel {
            0 => v.normal = [1., 0., 0.],
            1 => v.uv[0] = 1.,
            2 => a.color[0] = 0.,
            3 => a.extra_uv[2][1] = 1.,
            4 => a.tangent = [1., 0., 0., 1.],
            _ => a.color[3] = 0.,
        }
        std::mem::swap(&mut vertices[peak], &mut v);
        std::mem::swap(&mut attrs[peak], &mut a);
        let detail = collapse(&vertices, &attrs);
        assert!(
            detail.contains(&(peak as u32)),
            "ignored attribute {channel}"
        );
        vertices[peak] = v;
        attrs[peak] = a;
    }
}

// Simulate fragmented GPU feedback while walking a shared cut. The planar
// grid has the same signed area at every possible level, so holes and
// duplicate submissions are observable even before every page has loaded.
#[test]
fn partial_visibility_receipts_preserve_a_complete_surface() -> Result<(), NativeError> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(160);
    let attrs = vec![Attributes::default(); v.len()];
    let mesh = Mesh::virtualized(&ctx, &v, &i, &attrs)?;
    let tree = mesh.pages.as_ref().unwrap();
    assert!(tree.nodes.iter().any(|node| node.parents > 1));
    let mut area = std::collections::HashMap::new();
    for (id, node) in tree.nodes.iter().enumerate() {
        let data = tree.store.root(id).unwrap();
        for cluster in &node.clusters {
            let ids = &data[cluster.first as usize..(cluster.first + cluster.count) as usize];
            let size = ids
                .as_chunks::<3>()
                .0
                .iter()
                .map(|tri| {
                    let [a, b, c] = tri.map(|index| {
                        let [x, y, _] = v[index as usize].position;
                        glam::DVec2::new(x.into(), y.into())
                    });
                    (b - a).perp_dot(c - a).abs() * 0.5
                })
                .sum::<f64>();
            area.insert(std::ptr::from_ref(cluster), size);
        }
    }
    let mut delayed = false;
    for frame in 1..=160 {
        let mut stats = SceneStats::default();
        let pages = tree.request(&ctx, Mat4::IDENTITY, [1024; 2], 1e-8, frame, &mut stats)?;
        let mut covered = 0.;
        for p in pages {
            assert!(p.parent.is_none());
            for span in p.spans {
                assert!(span.refine.is_none());
                for c in span.clusters {
                    covered += area[&std::ptr::from_ref(c)];
                }
                if let Some((probe, t)) = span.probe {
                    let target = tree
                        .demands
                        .iter()
                        .position(|d| Rc::ptr_eq(d, &probe))
                        .unwrap();
                    assert!(
                        tree.nodes[target].clusters[0].finer.is_none(),
                        "GPU feedback on a coarse dependency can strand visible descendants"
                    );
                    let visible = frame > 30 || !target.is_multiple_of(3);
                    delayed |= !visible;
                    probe.accept(t, visible);
                }
            }
        }
        assert!(
            (covered - 4.).abs() < 1e-6,
            "coverage {covered} on frame {frame}"
        );
        if stats.page_fallbacks == 0 {
            assert!(delayed);
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("shared refinement did not settle");
}

#[test]
fn refinements_only_charge_indices_and_can_start_on_frame_zero() -> Result<(), NativeError> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(96);
    let attrs = vec![Attributes::default(); v.len()];
    let mesh = Mesh::virtualized(&ctx, &v, &i, &attrs)?;
    let tree = mesh.pages.as_ref().unwrap();
    let mut stats = SceneStats::default();
    let roots = tree.request(&ctx, Mat4::IDENTITY, [64; 2], f32::MAX, 0, &mut stats)?;
    assert!(!roots.is_empty());
    let expected: u64 = roots.iter().map(|page| u64::from(page.count) * 4).sum();
    assert_eq!(stats.page_upload_bytes, expected);
    assert_eq!(stats.resident_bytes, expected);
    assert_eq!(stats.compressed_page_bytes, tree.store.compressed as u64);
    assert_eq!(tree.cache.borrow().tick, 1);
    for (id, _) in tree.nodes.iter().enumerate() {
        assert_eq!(tree.store.bytes(id), tree.store.count(id) as usize * 4);
    }
    Ok(())
}

#[test]
fn lost_receipts_after_an_occluded_view_do_not_strand_visible_pages() -> Result<(), NativeError> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let (v, i) = grid(96);
    let mesh = Mesh::virtualized(&ctx, &v, &i, &vec![Attributes::default(); v.len()])?;
    let tree = mesh.pages.as_ref().unwrap();
    // Parent pages decode asynchronously. Start the occluded interval
    // when a leaf actually asks for feedback, regardless of worker latency.
    let mut first_receipt = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    for frame in 1.. {
        let mut stats = SceneStats::default();
        let pages = tree.request(&ctx, Mat4::IDENTITY, [512; 2], 1e-8, frame, &mut stats)?;
        for page in pages {
            for (probe, tick) in page.spans.into_iter().filter_map(|s| s.probe) {
                if frame < *first_receipt.get_or_insert(frame) + 3 {
                    probe.accept(tick, false);
                }
            }
        }
        if stats.page_fallbacks == 0 {
            let first = first_receipt.expect("no leaf feedback was requested");
            // Three occluded frames, then three ticks without any receipt.
            assert!(frame >= first + 6, "leaf loaded before feedback timeout");
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("previously hidden leaf never requested after dropped receipts")
}
