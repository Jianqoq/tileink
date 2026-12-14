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
mod pipeline;
mod store;
pub(in crate::native::scene3d::pbr) use pipeline::Programs;
#[cfg(test)]
mod tests;

const WIDTH: u32 = 1024;
type Result<T> = std::result::Result<T, NativeError>;
type Recording<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(in crate::native::scene3d) struct Stream {
    pub(in crate::native::scene3d::pbr) atlas: NativeTexture,
    pub(in crate::native::scene3d::pbr) proxy: Rc<graphics::Geometry>,
    store: store::Pages,
    graph: crate::native::runtime::buffer::Buffer,
    clusters: crate::native::runtime::buffer::Buffer,
    exact: Exact,
}
struct Exact {
    live: RefCell<Weak<graphics::Geometry>>,
    vertices: Vec<u8>,
    count: usize,
    indices: Vec<u8>,
    len: usize,
}
fn encode<T>(values: &[T]) -> Result<Vec<u8>> {
    meshopt::encode_vertex_buffer(values).map_err(|e| invalid(&e.to_string()))
}
impl Stream {
    pub(in crate::native::scene3d::pbr) const fn texels(&self) -> u32 {
        self.store.texels()
    }
    pub(in crate::native::scene3d) fn exact(
        &self,
        ctx: &NativeContext,
    ) -> Result<Rc<graphics::Geometry>> {
        let data = &self.exact;
        if let Some(g) = data.live.borrow().upgrade() {
            return Ok(g);
        }
        let v = meshopt::decode_vertex_buffer::<[u32; 22]>(&data.vertices, data.count)
            .map_err(|e| invalid(&e.to_string()))?;
        let i = meshopt::decode_vertex_buffer::<u32>(&data.indices, data.len)
            .map_err(|e| invalid(&e.to_string()))?;
        let g = Rc::new(
            ctx.adapter
                .upload_geometry(bytemuck::cast_slice(&v), bytemuck::cast_slice(&i))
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
    /// Exact passes share a transient upload until the last receipt retires.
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
            live: RefCell::default(),
            vertices: encode(bytemuck::cast_slice::<_, [u32; 22]>(&pack_vertices(v, a)?))?,
            count: v.len(),
            indices: encode(i)?,
            len: i.len(),
        };
        let store = store::Pages::pack(&build::hierarchy(v, i, a)?, v, a, bytes)?;
        let graph =
            crate::native::runtime::buffer::Buffer::new(&ctx.adapter, store.graph.len() * 4)
                .map_err(NativeError::Recording)?;
        let clusters =
            crate::native::runtime::buffer::Buffer::new(&ctx.adapter, store.clusters.len() * 16)
                .map_err(NativeError::Recording)?;
        let atlas = ctx.create_texture_format(
            [WIDTH, store.texels() / WIDTH],
            1,
            false,
            crate::ShaderTextureFormat::Rgba32Float,
        )?;
        let proxy = Rc::new(
            ctx.adapter
                .upload_geometry(&[0; 3 * 88], bytemuck::cast_slice(&[0_u32, 1, 2]))
                .map_err(NativeError::Recording)?,
        );
        Ok(Self {
            pages: None,
            geometry: Geometry::Streamed(Box::new(Stream {
                atlas,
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
