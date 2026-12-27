//! Select one complete index level per placement. A single stream may feed
//! many levels, each of which keeps its own BLAS shared by all its instances.
//! The selection happens before both raster and ray submission.
use super::{FxHashMap, Result, Vec3, invalid, pool};
use crate::native::scene3d::deform::PoseView;
use crate::native::scene3d::{
    LodChain, Renderer3D, SceneFrame, SceneStats, View,
    pbr::{Instance, Material, RayGeometry, Scene},
};
use std::{cell::Cell, rc::Rc};

mod travel;
use crate::native::scene3d::sampling::scene::{PoseSlot, QueryView};
type Envelope = Rc<Cell<Option<[Vec3; 2]>>>;

struct RigidPages {
    count: usize,
    bytes: u64,
    acceleration: u64,
}

/// A stationary view can retain rigid cuts and GPU pose levels bounded
/// by a fixed envelope. Host-tracked cuts must reevaluate their motion.
pub(in crate::native::scene3d) struct Selection {
    camera: View,
    travel: Option<travel::Travel>,
    bounds: Vec<(Envelope, [Vec3; 2])>,
    rigid: Option<RigidPages>,
    simplified: usize,
}
impl Selection {
    pub(in crate::native::scene3d) fn new(
        scene: &Scene<'_>,
        camera: View,
        stats: &SceneStats,
        size: [u32; 2],
        query: Option<&QueryView>,
    ) -> Option<Self> {
        let mut seen = rustc_hash::FxHashSet::default();
        let mut bounds = Vec::new();
        let mut has_rigid = false;
        for i in scene.instances {
            let chain = i.geometry;
            if !chain.levels.is_empty() {
                return None;
            }
            if chain.original.lod_source().is_some() {
                if chain.stream.is_some() {
                    return None;
                }
                has_rigid = true;
            }
            let Some(stream) = chain.stream else { continue };
            if chain.original.pose_levels.is_some() && seen.insert(Rc::as_ptr(&stream.bounds)) {
                bounds.push((Rc::clone(&stream.bounds), stream.bounds.get()?));
            }
        }
        // Even when no page was simplified, moving the camera can change
        // the rigid cut. Only pose-only scenes support incremental travel.
        let travel = if has_rigid || bounds.is_empty() {
            None
        } else {
            query.and_then(|q| travel::Travel::capture(scene, camera, size, q))
        };
        Some(Self {
            camera,
            travel,
            bounds,
            rigid: has_rigid.then_some(RigidPages {
                count: stats.virtual_pages,
                bytes: stats.resident_bytes,
                acceleration: stats.lod_acceleration_bytes,
            }),
            simplified: stats.simplified,
        })
    }
    pub(in crate::native::scene3d) const fn report(&self, stats: &mut SceneStats) {
        stats.simplified = self.simplified;
        if let Some(pages) = &self.rigid {
            stats.virtual_pages = pages.count;
            stats.resident_bytes = pages.bytes;
            stats.lod_acceleration_bytes = pages.acceleration;
        }
    }
    pub(in crate::native::scene3d) fn valid(&self, view: View) -> bool {
        if self.rigid.is_some() && !travel::same_view(view, self.camera) {
            return false;
        }
        self.bounds.is_empty()
            || (self.bounds.iter().all(|(state, b)| state.get() == Some(*b))
                && (travel::same_view(view, self.camera)
                    || self.travel.as_ref().is_some_and(|p| p.prepare(view))))
    }
    pub(in crate::native::scene3d) fn advance(
        &mut self,
        view: View,
    ) -> Option<Vec<(usize, PoseSlot)>> {
        if self.bounds.is_empty() || travel::same_view(view, self.camera) {
            return Some(Vec::new());
        }
        let travel = self.travel.as_mut()?;
        self.camera = view;
        Some(travel.advance(&mut self.simplified))
    }
}

fn supported(m: &Material) -> bool {
    // Thin diffuse transmission is a surface response. Keep the surface
    // double sided and use its original material in every pass. A boundary
    // of a volume or opacity texture needs additional coverage information.
    !m.blend
        && m.cutoff.is_none()
        && m.transmission == 0.
        && m.shader.is_none()
        && (m.emissive_strength <= 0. || m.emissive == [0.; 3])
}

pub(in crate::native::scene3d) fn render(
    scene: &Scene<'_>,
    renderer: &mut Renderer3D,
    view: View,
    size: [u32; 2],
    geometry: Option<RayGeometry>,
    draw: impl FnOnce(&Scene<'_>, &mut Renderer3D) -> Result<SceneFrame>,
) -> Result<SceneFrame> {
    if size.contains(&0)
        || !scene
            .instances
            .iter()
            .any(|i| i.geometry.original.pose_levels.is_some())
    {
        return pool::render(scene, renderer, view, size, geometry, draw);
    }
    let projection = PoseView::new(view, size, scene.max_error_pixels)?;
    let mut choices = Vec::with_capacity(scene.instances.len());
    let mut chains = Vec::new();
    let mut selected = FxHashMap::default();
    let mut simplified = 0;
    for i in scene.instances {
        let chain = i.geometry;
        let mut choice = None;
        if let Some(set) = &chain.original.pose_levels {
            let material = scene
                .materials
                .get(i.material)
                .ok_or_else(|| invalid("missing posed LOD material"))?;
            let allowed = if supported(material) {
                chain
                    .stream
                    .and_then(|s| s.bounds.get())
                    .map_or(0., |b| projection.allowance(i.model, b))
            } else {
                0.
            };
            if allowed < set.floor {
                return Err(invalid(
                    "resident pose is too coarse for this view or material; rebind the pose source",
                ));
            }
            let n = set.levels.partition_point(|(error, _)| *error <= allowed);
            if n > 0
                && let Some(stream) = chain.stream
            {
                let m = &set.levels[n - 1].1;
                let key = (
                    std::ptr::from_ref(m),
                    std::ptr::from_ref(stream),
                    chain.previous.map(std::ptr::from_ref),
                );
                let id = *selected.entry(key).or_insert(chains.len());
                if id == chains.len() {
                    chains.push(LodChain::new(m).with_stream(stream, chain.previous)?);
                }
                choice = Some(id);
            }
            simplified += usize::from(set.floor > 0. || choice.is_some());
        }
        choices.push(choice);
    }
    if chains.is_empty() {
        let mut result = pool::render(scene, renderer, view, size, geometry, draw)?;
        result.stats.simplified += simplified;
        return Ok(result);
    }
    let instances = scene
        .instances
        .iter()
        .zip(choices)
        .map(|(i, c)| Instance {
            geometry: c.map_or(i.geometry, |id| &chains[id]),
            motion_id: i.motion_id,
            model: i.model,
            material: i.material,
        })
        .collect::<Vec<_>>();
    let resolved = Scene {
        atlas: scene.atlas,
        materials: scene.materials,
        instances: &instances,
        msaa: scene.msaa,
        max_error_pixels: scene.max_error_pixels,
        max_transparent_layers: scene.max_transparent_layers,
    };
    let mut result = pool::render(&resolved, renderer, view, size, geometry, draw)?;
    result.stats.simplified += simplified;
    Ok(result)
}
