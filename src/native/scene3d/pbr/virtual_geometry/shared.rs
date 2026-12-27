//! One complete, camera-dependent DAG cut for both indexed rasterization
//! and ray queries. Only selected geometry is uploaded. The original
//! topology stays available even when every visible instance is coarse.
use super::{
    Attributes, Bounds, Mat4, Mesh, NativeContext, NativeError, Node, Rc, RefCell, Vertex, build,
    graphics, invalid, store::Store,
};
use crate::native::scene3d::{ClusterSource, Geometry, MegaGeometrySettings, deform::Stream};
use glam::Vec3;
use rustc_hash::FxHashMap;
use std::{cell::Cell, rc::Weak};
mod pool;
mod posed;
mod traversal;
pub(in crate::native::scene3d) use pool::Pool;
pub(in crate::native::scene3d) use posed::{Selection, render};
type Result<T> = std::result::Result<T, NativeError>;

pub(in crate::native::scene3d) struct Source {
    vertices: Vec<Vertex>,
    attributes: Option<Vec<Attributes>>,
    indices: Vec<u8>,
    full_count: usize,
    index_count: usize,
    leading: bool,
    nodes: Vec<Node>,
    traversal: traversal::Tree,
    vertex_limit: usize,
    pages: Store,
    // The compact index prefix is sufficient for raster and standard BLAS.
    // A full rigid mesh is one allocation. Only posed geometry or an
    // externally supplied bind mesh lends its vertices to another cut.
    exact: [RefCell<Weak<graphics::Geometry>>; 2],
    // Every posed cut has the same UVs and bind order. Retain a weak
    // reference to reuse those vertices without pinning obsolete indices.
    bind: RefCell<Weak<graphics::Geometry>>,
    tracked_pose: Cell<bool>,
    // Blender's per-face provoking vertices can split an otherwise connected
    // surface. Weld *only* exact attribute matches for simplification.
    aliases: Vec<[u32; 2]>,
}

impl Mesh {
    /// Precompute a continuous hierarchy for shared raster and ray geometry.
    /// Zero scene error always binds the exact source. Nonzero error permits
    /// complete, attribute-aware refinements within the projection threshold.
    /// # Errors
    /// Invalid input, hierarchy construction or compression failure.
    pub fn with_continuous_lod(
        ctx: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[Attributes]>,
    ) -> Result<Self> {
        let settings = ctx.mega_geometry_settings();
        if indices.len() <= 3 * settings.cluster_triangles as usize
            && vertices.len() <= settings.cluster_vertices as usize
        {
            return Self::with_spatial_ray_clusters(ctx, vertices, indices, attributes);
        }
        Self::upload(
            ctx,
            vertices,
            indices,
            attributes,
            ClusterSource::Continuous,
        )
    }

    /// Add the shared hierarchy to an existing full-detail mesh. Supply
    /// the same vertices, attributes and indices as for the original upload.
    /// Fixed meshes lend their existing vertex allocation to exact draws.
    /// # Errors
    /// Returns an error for inconsistent layouts or invalid source geometry.
    pub fn continuous_lod_variant(
        &self,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[Attributes]>,
    ) -> Result<Self> {
        if vertices.len() != self.vertices
            || indices.len() != self.count as usize
            || attributes.is_some() != self.extended
        {
            return Err(invalid("incompatible continuous LOD mesh"));
        }
        let variant = Self::with_continuous_lod(&self.context, vertices, indices, attributes)?;
        if let Geometry::Fixed(bind) = &self.geometry
            && let Some(src) = variant.lod_source()
        {
            *src.bind.borrow_mut() = Rc::downgrade(bind);
        }
        Ok(variant)
    }
    pub(in crate::native::scene3d) const fn lod_source(&self) -> Option<&Rc<Source>> {
        match &self.geometry {
            Geometry::Continuous(s) => Some(s),
            _ => None,
        }
    }
}

impl Source {
    pub(in crate::native::scene3d) fn new(
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[Attributes]>,
        stored: &[u32],
        settings: MegaGeometrySettings,
    ) -> Result<Self> {
        let defaults;
        let extra = if let Some(a) = attributes {
            super::super::geometry::validate_attributes(vertices, a)?;
            a
        } else {
            defaults = vec![Attributes::default(); vertices.len()];
            &defaults
        };
        let mut table = FxHashMap::default();
        let mut aliases = Vec::new();
        let canonical: Vec<_> = vertices
            .iter()
            .zip(extra)
            .enumerate()
            .map(|(id, (v, a))| {
                let id = id as u32;
                let first = *table
                    .entry((bytemuck::bytes_of(v), bytemuck::bytes_of(a)))
                    .or_insert(id);
                if first != id {
                    aliases.push([first, id]);
                }
                first
            })
            .collect();
        let welded: Vec<_> = indices.iter().map(|&i| canonical[i as usize]).collect();
        let mut nodes = build::hierarchy(vertices, &welded, extra, settings)?;
        let pages = Store::pack(vertices.len(), &mut nodes)?;
        Ok(Self {
            vertices: vertices.into(),
            attributes: attributes.map(<[_]>::to_vec),
            indices: meshopt::encode_vertex_buffer(stored).map_err(|e| invalid(&e.to_string()))?,
            full_count: indices.len(),
            index_count: stored.len(),
            leading: attributes.is_none()
                && crate::native::scene3d::triangle_numbers(indices)
                    != graphics::PrimitiveId::Hardware,
            traversal: traversal::Tree::build(&nodes, settings.node_width as usize),
            vertex_limit: settings.cluster_vertices as usize,
            nodes,
            pages,
            exact: Default::default(),
            bind: RefCell::default(),
            tracked_pose: Cell::default(),
            aliases,
        })
    }

    pub(in crate::native::scene3d) fn holds(&self, g: &Rc<graphics::Geometry>) -> bool {
        self.exact
            .iter()
            .any(|s| s.borrow().as_ptr() == Rc::as_ptr(g))
    }
    fn binding(&self) -> Option<Rc<graphics::Geometry>> {
        self.bind.borrow().upgrade()
    }
    pub(in crate::native::scene3d) fn exact(
        &self,
        ctx: &NativeContext,
        clustered: bool,
    ) -> Result<Rc<graphics::Geometry>> {
        let slot = &self.exact[usize::from(clustered && self.full_count < self.index_count)];
        if let Some(g) = slot.borrow().upgrade() {
            return Ok(g);
        }
        let indices = meshopt::decode_vertex_buffer::<u32>(&self.indices, self.index_count)
            .map_err(|e| invalid(&e.to_string()))?;
        let indices = if clustered {
            &indices[..]
        } else {
            &indices[..self.full_count]
        };
        let g = if let Some(bind) = self.binding() {
            Rc::new(
                ctx.adapter
                    .upload_indices(&bind, bytemuck::cast_slice(indices))
                    .map_err(NativeError::Recording)?,
            )
        } else {
            let packed;
            let bytes = if let Some(a) = &self.attributes {
                packed = super::super::pack_vertices(&self.vertices, a)?;
                bytemuck::cast_slice(&packed)
            } else {
                bytemuck::cast_slice(&self.vertices)
            };
            let indices = bytemuck::cast_slice(indices);
            let upload = if self.tracked_pose.get() {
                ctx.adapter.upload_page_geometry(bytes, indices, None)
            } else {
                ctx.adapter.upload_geometry(bytes, indices)
            };
            Rc::new(upload.map_err(NativeError::Recording)?)
        };
        if self.tracked_pose.get() {
            *self.bind.borrow_mut() = Rc::downgrade(&g);
        }
        g.account(&ctx.mega_geometry.geometry);
        *slot.borrow_mut() = Rc::downgrade(&g);
        Ok(g)
    }

    fn refine(
        &self,
        clip: Mat4,
        size: [u32; 2],
        pixels: f32,
        motion: Motion,
        open: &mut [bool],
    ) -> bool {
        if !clip.is_finite() {
            return false;
        }
        // A child's demand propagates to every parent. Only after the final
        // union can all incoming spans be removed together. Offscreen nodes
        // have no camera error bound, so retain their exact occluders.
        self.traversal
            .refine(&self.nodes, clip, size, pixels, motion, open);
        self.close_parents(open)
    }

    fn close_parents(&self, open: &mut [bool]) -> bool {
        let mut reduced = false;
        for (id, node) in self.nodes.iter().enumerate() {
            if !open[id] {
                open[id] = node.parents == 0
                    || node
                        .clusters
                        .iter()
                        .any(|c| c.finer.is_some_and(|j| open[j]));
                reduced |= !open[id];
            }
        }
        reduced
    }

    fn cut_page_count(&self, open: &[bool]) -> usize {
        self.nodes
            .iter()
            .zip(open)
            .filter(|(node, active)| {
                **active
                    && node
                        .clusters
                        .iter()
                        .any(|c| c.finer.is_none_or(|j| !open[j]))
            })
            .count()
    }

    fn cut(&self, open: &[bool]) -> Cut {
        let mut selected = Vec::new();
        for (id, node) in self.nodes.iter().enumerate().filter(|(i, _)| open[*i]) {
            for c in &node.clusters {
                if c.finer.is_none_or(|j| !open[j]) {
                    selected.push(Span {
                        page: id,
                        first: c.first,
                        count: c.count,
                    });
                }
            }
        }
        Cut(selected)
    }

    fn load(
        &self,
        ctx: &NativeContext,
        cut: &Cut,
        posed: bool,
        clustered: bool,
        bind: Option<&graphics::Geometry>,
        streams: &[graphics::GeometryPool; 2],
    ) -> Result<Mesh> {
        let mut indices = Vec::new();
        let mut labels = Vec::new();
        for group in cut.0.chunk_by(|a, b| a.page == b.page) {
            let page = self.pages.root(group[0].page).map_err(|e| invalid(&e))?;
            for s in group {
                let label = labels.len() as u32;
                let start = s.first as usize;
                let end = start + s.count as usize;
                indices.extend_from_slice(
                    page.get(start..end)
                        .ok_or_else(|| invalid("invalid refinement span"))?,
                );
                if clustered {
                    labels.resize(indices.len() / 3, label);
                }
            }
        }
        if posed {
            let clusters = ClusterSource::SharedPage {
                labels: clustered.then_some(&labels),
                bind,
                streams: None,
            };
            // Pose streams use original vertex IDs on both sides of a cut.
            let mesh = Mesh::upload(
                ctx,
                &self.vertices,
                &indices,
                self.attributes.as_deref(),
                clusters,
            )?;
            *self.bind.borrow_mut() = Rc::downgrade(&mesh.exact()?);
            return Ok(mesh);
        }
        // A rigid cut uploads only referenced vertices. No full-resolution
        // device allocation is needed just to display a coarse page.
        let gather = compact_indices(&mut indices, self.leading, self.vertices.len());
        if clustered && self.leading {
            split_provoking(&indices, &mut labels, self.vertex_limit);
        }
        let clusters = ClusterSource::SharedPage {
            labels: clustered.then_some(&labels),
            bind,
            streams: Some(streams),
        };
        let verts: Vec<_> = gather.iter().map(|&i| self.vertices[i as usize]).collect();
        let attrs = self
            .attributes
            .as_ref()
            .map(|v| gather.iter().map(|&i| v[i as usize]).collect::<Vec<_>>());
        Mesh::upload(ctx, &verts, &indices, attrs.as_deref(), clusters)
    }
}

// Per-face provoking corners can increase the vertex count after the
// meshlets have been built. Only subdivide existing automatic spans.
fn split_provoking(indices: &[u32], labels: &mut [u32], limit: usize) {
    let mut seen = rustc_hash::FxHashSet::default();
    let mut previous = None;
    let mut next = 0;
    for (face, label) in indices.as_chunks::<3>().0.iter().zip(labels) {
        if previous.replace(*label) != Some(*label) {
            seen.clear();
            next += 1;
        }
        seen.extend(face.iter().copied());
        if seen.len() > limit {
            seen.clear();
            seen.extend(face.iter().copied());
            next += 1;
        }
        *label = next;
    }
}

// A camera pass chooses its primitive-ID shader for the whole draw list.
// Preserve the source's provoking vertex convention even after welding and
// re-clustering. Other corners can reuse any identical source vertex.
fn compact_indices(indices: &mut [u32], leading: bool, vertices: usize) -> Vec<u32> {
    // Keep the dense lookup bounded by the index buffer itself. A small
    // page referencing a large source must still cost only O(page size).
    if vertices <= indices.len() {
        let mut remap = vec![u32::MAX; vertices];
        compact_with(indices, leading, |vertex, next| {
            let slot = &mut remap[vertex as usize];
            if *slot == u32::MAX {
                *slot = next;
            }
            *slot
        })
    } else {
        let mut remap = FxHashMap::default();
        compact_with(indices, leading, |vertex, next| {
            *remap.entry(vertex).or_insert(next)
        })
    }
}

fn compact_with(
    indices: &mut [u32],
    leading: bool,
    mut first: impl FnMut(u32, u32) -> u32,
) -> Vec<u32> {
    let mut gather = Vec::new();
    if leading {
        for v in indices.iter_mut().step_by(3) {
            let id = gather.len() as u32;
            gather.push(*v);
            first(*v, id);
            *v = id;
        }
    }
    for tri in indices.as_chunks_mut::<3>().0 {
        for v in &mut tri[usize::from(leading)..] {
            let next = gather.len() as u32;
            let slot = first(*v, next);
            if slot == next {
                gather.push(*v);
            }
            *v = slot;
        }
    }
    gather
}

#[derive(Clone, Copy, Default)]
struct Motion {
    lo: Vec3,
    hi: Vec3,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Span {
    page: usize,
    first: u32,
    count: u32,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Cut(Vec<Span>);

/// The upload computes one conservative displacement interval for the whole
/// mesh. Uniform translations cancel. The interval diameter bounds additional
/// error between any two interpolated points, including simplified faces.
pub(in crate::native::scene3d) struct Tracking {
    source: Weak<Source>,
    current: Cell<Option<(u64, Motion)>>,
}
impl Tracking {
    pub(in crate::native::scene3d) fn update(&self, stream: &Stream, v: &[Vertex]) {
        self.current.set(None);
        let Some(s) = self.source.upgrade() else {
            return;
        };
        if s.vertices.len() != v.len()
            || s.aliases.iter().any(|&[a, b]| {
                let (a, b) = (&v[a as usize], &v[b as usize]);
                a.position != b.position || a.normal != b.normal
            })
        {
            return;
        }
        let mut lo = Vec3::INFINITY;
        let mut hi = Vec3::NEG_INFINITY;
        for (now, bind) in v.iter().zip(&s.vertices) {
            let d = Vec3::from(now.position) - Vec3::from(bind.position);
            lo = lo.min(d);
            hi = hi.max(d);
        }
        if lo.is_finite() && hi.is_finite() {
            self.current
                .set(Some((stream.storage.version.get(), Motion { lo, hi })));
        }
    }
    fn motion(stream: &Stream, source: &Rc<Source>) -> Option<Motion> {
        let tracking = stream.refinement.as_ref()?;
        let (version, delta) = tracking.current.get()?;
        (version == stream.storage.version.get() && tracking.source.as_ptr() == Rc::as_ptr(source))
            .then_some(delta)
    }
}
impl Stream {
    /// Track the bind mesh for pose-aware refinement on subsequent CPU uploads.
    /// The specified pose is also uploaded, so the bound and position buffer
    /// always describe the same version. GPU-written poses retain full detail
    /// unless a matching external evaluation supplies a fresh bound.
    /// # Errors
    /// Mismatched counts, devices, or invalid pose data.
    pub fn from_lod_vertices(
        mesh: &Mesh,
        vertices: &[Vertex],
    ) -> Result<(Self, crate::NativeSubmission)> {
        if vertices.len() != mesh.vertices {
            return Err(invalid("pose vertex count mismatch"));
        }
        let (mut stream, upload) = Self::from_evaluated_vertices(&mesh.context, vertices)?;
        if let Some(source) = mesh.lod_source() {
            source.tracked_pose.set(true);
            let tracking = Tracking {
                source: Rc::downgrade(source),
                current: Cell::new(None),
            };
            tracking.update(&stream, vertices);
            stream.refinement = Some(tracking);
        }
        Ok((stream, upload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mega_geometry_provoking_vertex_splits_respect_the_configured_cap() {
        let mut ids = [0, 1, 2, 0, 1, 3, 0, 3, 2, 0, 2, 4];
        let mut labels = [7, 7, 7, 14];
        compact_indices(&mut ids, true, 5);
        split_provoking(&ids, &mut labels, 4);
        // The second span cannot merge with the next original cluster.
        assert_eq!(labels, [1, 2, 3, 4]);
    }

    #[test]
    fn page_compaction_keeps_provoking_corners_and_winding() {
        let original = [4, 8, 5, 4, 5, 2, 8, 4, 9, 4, 8, 2];
        for leading in [true, false] {
            let mut indices = original;
            let gather = compact_indices(&mut indices, leading, 10);
            let mut sparse = original;
            let remap = compact_indices(&mut sparse, leading, usize::MAX);
            assert_eq!(indices, sparse);
            assert_eq!(gather, remap);
            assert_eq!(indices.map(|i| gather[i as usize]), original);
            if leading {
                assert_eq!(
                    [indices[0], indices[3], indices[6], indices[9]],
                    [0, 1, 2, 3]
                );
            }
            assert_eq!(gather.len(), 5 + 2 * usize::from(leading));
        }
    }

    #[test]
    fn flat_lod_grid() {
        let mut v = Vec::new();
        let mut ids = Vec::new();
        for y in 0..=64u32 {
            for x in 0..=64 {
                v.push(Vertex {
                    position: [x as f32 / 32. - 1., y as f32 / 32. - 1., 0.],
                    normal: [0., 0., 1.],
                    uv: [x as f32 / 64., y as f32 / 64.],
                });
                if x < 64 && y < 64 {
                    let i = y * 65 + x;
                    ids.extend([i, i + 1, i + 66, i, i + 66, i + 65]);
                }
            }
        }
        let src = Source::new(&v, &ids, None, &ids, Default::default()).unwrap();
        let projection = crate::scene3d::View::default().matrices([64; 2]).unwrap();
        let near = projection * Mat4::from_translation(Vec3::Z);
        let far = projection * Mat4::from_translation(-8. * Vec3::Z);
        let hidden = projection * Mat4::from_translation(12. * Vec3::X);
        let mut open = vec![false; src.nodes.len()];
        assert!(src.refine(far, [64; 2], 0.25, Motion::default(), &mut open));
        let cut = src.cut(&open);
        let count_pages = |cut: &Cut| cut.0.chunk_by(|a, b| a.page == b.page).count();
        assert_eq!(src.cut_page_count(&open), count_pages(&cut));
        assert!(src.cut_page_count(&open) < src.nodes.len());
        let mut area = 0.;
        let mut count = 0;
        for span in &cut.0 {
            let page = src.pages.root(span.page).unwrap();
            let range = span.first as usize..(span.first + span.count) as usize;
            for tri in page[range].as_chunks::<3>().0 {
                let [a, b, c] = tri.map(|i| Vec3::from(v[i as usize].position));
                let signed = (b - a).cross(c - a).z;
                assert!(signed > 0.);
                area += signed * 0.5;
                count += 3;
            }
        }
        assert_eq!(area, 4.);
        assert!(count < ids.len());
        // Refining a different placement can only tighten a shared cut.
        let mut occluder = open.clone();
        assert!(!src.refine(hidden, [64; 2], 0.25, Motion::default(), &mut occluder));
        assert!(!src.refine(near, [64; 2], 1e-12, Motion::default(), &mut open));
        assert!(open.iter().all(|&x| x));
        assert_eq!(src.cut_page_count(&open), count_pages(&src.cut(&open)));
    }
}
