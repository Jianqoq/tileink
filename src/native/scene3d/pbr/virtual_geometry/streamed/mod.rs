//! Static meshes that don't keep a second, exact vertex/index allocation
//! on the GPU. The camera reads local pages. Only a pass that actually
//! needs the original topology holds an exact geometry lease.
use super::{
    Attributes, Bounds, Demand, Feedback, Mesh, NativeContext, NativeError, Node, SceneStats,
    Vertex, build, graphics, invalid,
};
use crate::native::{
    NativeTexture,
    runtime::compute::{ComputeBatch, ResourceId},
    scene3d::{
        Geometry,
        pbr::{Frame, pack_vertices},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
mod codec;
mod disk;
mod exact;
use disk::Payload;
mod pipeline;
mod pool;
pub(in crate::native) use pool::Pool;
mod store;
pub(in crate::native::scene3d::pbr) use pipeline::Programs;
#[cfg(test)]
mod tests;

const WIDTH: u32 = 1024;
type Result<T> = std::result::Result<T, NativeError>;
type Recording<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(in crate::native::scene3d) struct Stream {
    atlas: RefCell<Option<NativeTexture>>,
    pub(in crate::native::scene3d::pbr) proxy: Rc<graphics::Geometry>,
    store: store::Pages,
    graph: crate::native::runtime::buffer::Buffer,
    clusters: crate::native::runtime::buffer::Buffer,
    exact: Exact,
}
/// Keep one view's geometry uploads warm across serial waits.
/// Only assets actually referenced in the current frame enter the next set.
/// The page pool has a separate budget. Oversized leases stay receipt-only.
#[derive(Default)]
pub(in crate::native::scene3d::pbr) struct Leases {
    live: rustc_hash::FxHashMap<*const graphics::Geometry, Rc<graphics::Geometry>>,
    bytes: u64,
}
impl Leases {
    pub(in crate::native::scene3d::pbr) fn retain(
        &mut self,
        mesh: &Mesh,
        g: &Rc<graphics::Geometry>,
    ) {
        let bytes = mesh.vertices as u64 * 88 + u64::from(mesh.count) * 4;
        if self.bytes + bytes <= 256 << 20 {
            self.live.entry(Rc::as_ptr(g)).or_insert_with(|| {
                self.bytes += bytes;
                Rc::clone(g)
            });
        }
    }
}
struct Exact {
    prefetch: RefCell<Option<exact::Request>>,
    live: RefCell<Weak<graphics::Geometry>>,
    vertices: Payload,
    count: usize,
    indices: Payload,
    len: usize,
}
fn encode<T>(values: &[T]) -> Result<Payload> {
    meshopt::encode_vertex_buffer(values)
        .map(Payload::Memory)
        .map_err(|e| invalid(&e.to_string()))
}
impl Stream {
    /// Sparse, screen-filling meshes are poor compute jobs. A full page
    /// triangle that covers over 128 pixels would serialize a workgroup.
    /// Route small in-memory meshes through the indexed hardware path.
    /// Bound the worst-case lease and never force synchronous disk reads.
    pub(in crate::native::scene3d::pbr) fn prefer_indexed(
        &self,
        bounds: Bounds,
        clip: glam::Mat4,
        size: [u32; 2],
    ) -> bool {
        let triangles = self.exact.len / 3;
        if !matches!(self.exact.indices, Payload::Memory(_))
            || triangles > 8192
            || self.exact.count > 24576
        {
            return false;
        }
        let Some(scale) = bounds.projected_scale(clip, size) else {
            return false;
        };
        let [a, b] = bounds.extents().map(glam::Vec3::from);
        let pixels = (b - a).length_squared() * scale * scale * 0.25;
        pixels.min(size[0] as f32 * size[1] as f32) > 128.0 * triangles as f32
    }

    pub(in crate::native::scene3d::pbr) const fn texels(&self) -> u32 {
        self.store.max_texels()
    }
    pub(in crate::native::scene3d) fn ray_mesh(
        &self,
        ctx: &NativeContext,
        tolerance: f32,
        budget: usize,
        visited: &mut rustc_hash::FxHashMap<usize, Rc<Mesh>>,
    ) -> Result<Option<Rc<Mesh>>> {
        self.store.ray_mesh(ctx, tolerance, budget, visited)
    }
    // Identity checks must never page the original mesh back in.
    pub(in crate::native::scene3d) fn holds_exact(
        &self,
        geometry: &Rc<graphics::Geometry>,
    ) -> bool {
        self.exact.live.borrow().as_ptr() == Rc::as_ptr(geometry)
    }
    pub(in crate::native::scene3d) fn exact(
        &self,
        ctx: &NativeContext,
    ) -> Result<Rc<graphics::Geometry>> {
        let data = &self.exact;
        if let Some(g) = data.live.borrow().upgrade() {
            return Ok(g);
        }
        let request = data.prefetch.take().unwrap_or_default();
        let (v, i) = request
            .get_or_init(|| exact::decode(&data.vertices, data.count, &data.indices, data.len))
            .as_ref()
            .map_err(|e| invalid(e))?;
        let g = Rc::new(
            ctx.adapter
                .upload_geometry(bytemuck::cast_slice(v), bytemuck::cast_slice(i))
                .map_err(NativeError::Recording)?,
        );
        data.live.replace(Rc::downgrade(&g));
        Ok(g)
    }
}
impl Mesh {
    /// Build paged geometry for GPU traversal and compute visibility on
    /// opaque single-sample cameras with positive LOD tolerance. The budget
    /// covers child slots only. Roots are pinned even at zero budget.
    /// Exact passes share uploads, with bounded one-frame retention per view.
    /// # Errors
    /// Rejects invalid triangles, attributes, or roots exceeding one atlas.
    pub fn streamed(
        ctx: &NativeContext,
        v: &[Vertex],
        i: &[u32],
        a: &[Attributes],
        bytes: usize,
    ) -> Result<Self> {
        Self::validate(v, i)?;
        let exact = Exact {
            prefetch: RefCell::default(),
            live: RefCell::default(),
            vertices: encode(bytemuck::cast_slice::<_, [u32; 22]>(&pack_vertices(v, a)?))?,
            count: v.len(),
            indices: encode(i)?,
            len: i.len(),
        };
        let store = store::Pages::pack(
            &build::hierarchy(v, i, a, ctx.mega_geometry_settings())?,
            v,
            a,
            bytes,
        )?;
        let graph =
            crate::native::runtime::buffer::Buffer::new(&ctx.adapter, store.graph.len() * 4)
                .map_err(NativeError::Recording)?;
        let clusters =
            crate::native::runtime::buffer::Buffer::new(&ctx.adapter, store.clusters.len() * 16)
                .map_err(NativeError::Recording)?;
        let proxy = Rc::new(
            ctx.adapter
                .upload_geometry(&[0; 3 * 88], bytemuck::cast_slice(&[0_u32, 1, 2]))
                .map_err(NativeError::Recording)?,
        );
        Ok(Self {
            pages: None,
            geometry: Geometry::Streamed(Rc::new(Stream {
                atlas: RefCell::default(),
                proxy,
                store,
                graph,
                clusters,
                exact,
            })),
            context: ctx.clone(),
            count: i.len() as u32,
            bounds: Bounds::from_indexed(v, i),
            extended: true,
            vertices: v.len(),
            usable_faces: Self::usable_faces(v, i),
            cluster_width: crate::native::scene3d::ray_clusters::choose(v, i)
                .min(ctx.mega_geometry_settings().implicit_width()),
            ray_partition: None,
            lod: None,
            pose_levels: None,
            software: None,
            emitter_bounds: None,
            #[cfg(feature = "dx12")]
            closed_box_faces: None,
            #[cfg(feature = "dx12")]
            ray_cuts: None,
            uv_pattern: 0,
            opacity_faces: None,
            opacity_charts: None,
            primitive_id: crate::native::runtime::graphics::PrimitiveId::Hardware,
        })
    }
}

/// Recorded once per camera. The first camera pass appends its draw to this
/// batch, preserving compute-to-sampling barriers without a second queue submit.
pub(in crate::native::scene3d::pbr) struct Visibility {
    pub batch: ComputeBatch,
    pub feedback: Option<Feedback>,
    pub start: std::time::Instant,
}
pub(in crate::native::scene3d::pbr) fn prepare(
    frame: &Frame<'_>,
    target: &NativeTexture,
    tolerance: f32,
    tick: u64,
    stats: &mut SceneStats,
) -> Result<Visibility> {
    let start = std::time::Instant::now();
    let mut batch = ComputeBatch::new();
    let feedback = pipeline::record(&mut batch, frame, target, tolerance, tick, stats)
        .map_err(|e| invalid(&e.to_string()))?;
    Ok(Visibility {
        batch,
        feedback,
        start,
    })
}
