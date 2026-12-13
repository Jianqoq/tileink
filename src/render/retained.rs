//! Per-renderer retained preparation, damage, history, and surface-cache decisions.
//!
//! GPU allocations are opaque owners; their API and retirement remain in the adapter.

use std::{collections::HashSet, rc::Rc};

use super::{
    damage_tiles::DamageTiles,
    incremental::{DamagePlan, IncrementalRenderConfig, IncrementalRenderStats, IncrementalState},
    output::ExternalTextureHistoryId,
    retained_surfaces::{
        RetainedSurface, RetainedSurfaceCache, RetainedSurfaceKind, RetainedSurfaceMeta,
        SurfaceAllocation,
    },
};
use crate::{
    Canvas,
    canvas::{RetainedFrame, RetainedSurfaceId},
    retained_scene::SceneVersion,
    shared::bounds::Bounds,
};

/// Coordinates retained state while the selected GPU adapter executes the resulting work.
pub(crate) struct RetainedRenderState<T> {
    config: IncrementalRenderConfig,
    incremental: IncrementalState,
    stats: IncrementalRenderStats,
    active_tiles: Option<DamageTiles>,
    history_valid: bool,
    history_owner: HistoryOwner,
    surfaces: RetainedSurfaceCache<T>,
    rendering_frame: Option<RetainedFrame>,
    dirty_backdrop_nodes: HashSet<crate::RetainedNodeId>,
    persistent_frame: Option<(u64, SceneVersion, RetainedFrame)>,
    /// Last frame whose node membership was applied to the retained surface cache. Pointer
    /// identity makes unchanged frames O(1); a bridging journal delta updates removals directly.
    surface_frame: Option<RetainedFrame>,
}

impl<T: SurfaceAllocation> Default for RetainedRenderState<T> {
    fn default() -> Self {
        Self::new(IncrementalRenderConfig::default())
    }
}

impl<T: SurfaceAllocation> RetainedRenderState<T> {
    pub(crate) fn new(config: IncrementalRenderConfig) -> Self {
        Self {
            config,
            incremental: IncrementalState::default(),
            stats: IncrementalRenderStats::default(),
            active_tiles: None,
            history_valid: false,
            history_owner: HistoryOwner::Internal,
            surfaces: RetainedSurfaceCache::new(config.retained_texture_budget_bytes),
            rendering_frame: None,
            dirty_backdrop_nodes: HashSet::new(),
            persistent_frame: None,
            surface_frame: None,
        }
    }

    pub(crate) const fn config(&self) -> IncrementalRenderConfig {
        self.config
    }

    pub(crate) fn set_config(&mut self, config: IncrementalRenderConfig) {
        self.config = config.validate();
        self.surfaces
            .set_budget(self.config.retained_texture_budget_bytes);
    }

    pub(crate) const fn stats(&self) -> &IncrementalRenderStats {
        &self.stats
    }

    pub(crate) const fn stats_mut(&mut self) -> &mut IncrementalRenderStats {
        &mut self.stats
    }

    pub(crate) const fn active_tiles(&self) -> Option<&DamageTiles> {
        self.active_tiles.as_ref()
    }

    /// Explicit force-full rendering never consumes retained backdrop history. Dirty-threshold
    /// redraws must still seed it: the next frame can return to incremental output and cannot
    /// reconstruct clean pre-backdrop pixels from a root texture containing the final frame.
    pub(crate) const fn bypasses_backdrop_cache(&self) -> bool {
        matches!(
            self.stats.full_redraw_reason,
            Some(crate::render::incremental::FullRedrawReason::Forced)
        )
    }

    pub(crate) fn set_active_tiles(&mut self, active: Option<DamageTiles>) {
        self.active_tiles = active;
    }

    #[cfg(test)]
    pub(crate) const fn take_active_tiles(&mut self) -> Option<DamageTiles> {
        self.active_tiles.take()
    }

    pub(crate) const fn invalidate(&mut self) {
        self.incremental.invalidate_renderer_state();
        self.history_valid = false;
    }

    pub(crate) const fn invalidate_history(&mut self) {
        self.history_valid = false;
    }

    pub(crate) fn set_history_owner(&mut self, owner: HistoryOwner) {
        if self.history_owner == owner {
            return;
        }
        self.history_owner = owner;
        self.history_valid = false;
    }

    #[allow(
        clippy::expect_used,
        reason = "Persistent materialization installs a retained frame before scene selection"
    )]
    pub(crate) fn select_materialized(
        &mut self,
        scene: Rc<Canvas>,
        materialized_reused: bool,
        scene_id: u64,
        version: SceneVersion,
    ) -> SelectedScene<'static> {
        let frame = if let Some((cached_id, cached_version, frame)) = &self.persistent_frame
            && (*cached_id, *cached_version) == (scene_id, version)
        {
            frame.clone()
        } else {
            // Read every new version, including raster-only frame overrides.
            let frame = scene
                .retained_frame()
                .expect("persistent materialized scene has retained identity");
            self.persistent_frame = Some((scene_id, version, frame.clone()));
            frame
        };
        SelectedScene::Retained {
            scene,
            frame,
            materialized_reused,
        }
    }

    #[cfg(test)]
    pub(crate) fn begin_frame(
        &mut self,
        frame: Option<RetainedFrame>,
        scene: &Canvas,
    ) -> DamagePlan {
        self.plan_frame(frame, scene, &rustc_hash::FxHashSet::default(), None)
    }

    pub(crate) fn plan_frame(
        &mut self,
        frame: Option<RetainedFrame>,
        scene: &Canvas,
        changed_inputs: &rustc_hash::FxHashSet<crate::ImageKey>,
        scroll: Option<[i32; 2]>,
    ) -> DamagePlan {
        if self.surfaces.take_backdrop_evicted() {
            self.history_valid = false;
        }
        let physical_size = scene.physical_size();
        let mut plan = self
            .incremental
            .plan(frame, physical_size, self.config, self.history_valid);
        // Persistent deltas already contain ordinary layer influence and indexed backdrop
        // propagation, so journal-connected scenes normally skip the command-tree oracle.
        if plan.changed_tiles.len() < plan.changed_tiles.total_tiles()
            && plan
                .frame
                .as_ref()
                .is_none_or(|frame| frame.requires_damage_propagation)
        {
            if let Some(dirty) = &plan.dirty_backdrops {
                self.dirty_backdrop_nodes = dirty.iter().copied().collect();
            } else {
                let propagated = scene.propagate_damage(&plan.retained_damage);
                self.dirty_backdrop_nodes = propagated.dirty_backdrops;
                plan.include_dependent_bounds(propagated.bounds, self.config);
            }
        } else {
            self.dirty_backdrop_nodes.clear();
        }
        // A queue write is independent of the scene journal. Merge its
        // painter-ordered dependencies without discarding structural damage.
        if !changed_inputs.is_empty() && !plan.stats.full_redraw {
            let propagated = scene.propagate_image_damage(changed_inputs);
            self.dirty_backdrop_nodes.extend(propagated.dirty_backdrops);
            plan.include_dependent_bounds(propagated.bounds, self.config);
        }
        if let Some(delta) = scroll.filter(|_| changed_inputs.is_empty()) {
            plan.apply_scroll(delta, physical_size, self.config);
        }
        if self.config.capture_active_tiles {
            plan.stats.active_tiles = plan.tiles.list().to_vec();
            plan.stats.active_tile_bounds = plan.tiles.coalesced_rects(physical_size);
        }
        self.stats = plan.stats.clone();
        self.active_tiles = (!plan.stats.full_redraw).then(|| plan.tiles.clone());
        self.rendering_frame.clone_from(&plan.frame);
        self.surfaces.begin_frame(!plan.stats.full_redraw);
        plan
    }

    #[allow(
        clippy::suspicious_operation_groupings,
        reason = "Delta continuity compares the prior version to from_version and the new frame to to_version"
    )]
    pub(crate) fn finish_frame(&mut self, plan: DamagePlan, rendered: bool, history_updated: bool) {
        self.surfaces.end_frame();
        let backdrop_history_valid = !self.surfaces.take_backdrop_evicted();
        if rendered {
            if let Some(frame) = &plan.frame {
                let same_nodes = self
                    .surface_frame
                    .as_ref()
                    .is_some_and(|previous| Rc::ptr_eq(&previous.nodes, &frame.nodes));
                let bridging_delta = self.surface_frame.as_ref().and_then(|previous| {
                    let delta = frame.delta.as_ref()?;
                    (previous.root == frame.root
                        && previous.version == delta.from_version
                        && frame.version == delta.to_version)
                        .then_some(delta)
                });
                if !same_nodes && let Some(delta) = bridging_delta {
                    let removed = delta
                        .patches
                        .iter()
                        .filter(|patch| patch.new.is_none())
                        .filter_map(|patch| patch.old.map(|node| node.id))
                        .collect();
                    self.surfaces.remove_nodes(&removed);
                } else if !same_nodes {
                    self.stats.retained_surface_nodes_scanned = frame.nodes.len() as u32;
                    let nodes = frame.nodes.iter().map(|node| node.id).collect();
                    self.surfaces.retain_nodes(&nodes);
                }
                self.surface_frame = Some(frame.clone());
            }
            self.incremental.commit(plan.frame);
            self.history_valid = history_updated && backdrop_history_valid;
        } else {
            self.history_valid = false;
        }
        self.active_tiles = None;
        self.rendering_frame = None;
        self.dirty_backdrop_nodes.clear();
    }

    pub(crate) fn surface_meta(
        &self,
        id: RetainedSurfaceId,
        kind: RetainedSurfaceKind,
        size: (u32, u32),
        origin: (i32, i32),
        bounds: Bounds,
    ) -> Option<RetainedSurfaceMeta> {
        Some(RetainedSurfaceMeta {
            revision: self.rendering_frame.as_ref()?.node_revision(id.node)?,
            kind,
            size,
            origin,
            bounds,
        })
    }

    pub(crate) fn surface_is_dirty(&self, bounds: Bounds) -> bool {
        self.active_tiles
            .as_ref()
            .is_none_or(|tiles| tiles.intersects_bounds(bounds))
    }

    pub(crate) fn local_damage_for_surface(
        &self,
        surface: Bounds,
        root_size: (u32, u32),
    ) -> Option<DamageTiles> {
        let active = self.active_tiles.as_ref()?;
        let mut local = DamageTiles::new((surface.width(), surface.height()));
        for bounds in active.coalesced_rects(root_size) {
            let bounds = bounds.intersect(surface);
            if !bounds.is_empty() {
                local.add_bounds(Bounds::new(
                    bounds.x0 - surface.x0,
                    bounds.y0 - surface.y0,
                    bounds.x1 - surface.x0,
                    bounds.y1 - surface.y0,
                ));
            }
        }
        Some(local)
    }

    pub(crate) fn take_matching_surface(
        &mut self,
        id: Option<RetainedSurfaceId>,
        meta: Option<RetainedSurfaceMeta>,
    ) -> Option<(RetainedSurfaceId, RetainedSurface<T>)> {
        let id = id?;
        let surface = self.surfaces.take(id)?;
        (Some(surface.meta) == meta).then_some((id, surface))
    }

    pub(crate) fn cache_surface(
        &mut self,
        id: Option<RetainedSurfaceId>,
        meta: Option<RetainedSurfaceMeta>,
        primary: T,
        secondary: Option<T>,
        backdrop_source: Option<T>,
    ) {
        if let (Some(id), Some(meta)) = (id, meta) {
            self.surfaces
                .insert(id, meta, primary, secondary, backdrop_source);
        }
    }

    pub(crate) fn insert_surface(&mut self, id: RetainedSurfaceId, surface: RetainedSurface<T>) {
        self.surfaces.insert(
            id,
            surface.meta,
            surface.primary,
            surface.secondary,
            surface.backdrop_source,
        );
    }

    pub(crate) fn backdrop_is_dirty(&self, id: Option<RetainedSurfaceId>) -> bool {
        self.active_tiles.is_none()
            || id.is_none_or(|id| self.dirty_backdrop_nodes.contains(&id.node))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum HistoryOwner {
    #[default]
    Internal,
    External(ExternalTextureHistoryId),
}

pub(crate) enum SelectedScene<'a> {
    Borrowed(&'a Canvas),
    Retained {
        scene: Rc<Canvas>,
        frame: RetainedFrame,
        materialized_reused: bool,
    },
}

impl SelectedScene<'_> {
    pub(crate) fn scene(&self) -> &Canvas {
        match self {
            Self::Borrowed(scene) => scene,
            Self::Retained { scene, .. } => scene,
        }
    }

    pub(crate) fn frame(&self) -> Option<RetainedFrame> {
        match self {
            Self::Borrowed(_) => None,
            Self::Retained { frame, .. } => Some(frame.clone()),
        }
    }

    pub(crate) const fn materialized_reused(&self) -> bool {
        matches!(
            self,
            Self::Retained {
                materialized_reused: true,
                ..
            }
        )
    }
}

#[cfg(test)]
mod tests;
