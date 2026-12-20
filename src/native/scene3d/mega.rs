//! Build parameters belong to the immutable mesh. Residency policy belongs to
//! the context. A camera can change its projection tolerance independently.
use super::{NativeContext, NativeError, Rc, invalid};
use crate::native::runtime::residency::Budget;
use std::cell::Cell;

/// Tileink's virtual geometry settings. No vendor scene library is required.
/// This does not select a ray backend, enable simplification or replace TLAS.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MegaGeometrySettings {
    /// Camera tolerance for continuous LOD, in output pixels. Use for
    /// `pbr::Scene::max_error_pixels`. Zero always requests exact geometry.
    pub lod_error_pixels: f32,
    /// Maximum automatic cluster size, in triangles (1..=256).
    pub cluster_triangles: u32,
    /// Maximum distinct indices per automatic cluster (3..=256).
    pub cluster_vertices: u32,
    /// Target clusters per jointly simplified group (2..=256).
    pub cluster_group_size: u32,
    /// Maximum fanout of the shared cut's spatial traversal (2..=64).
    pub node_width: u32,
    /// Cluster acceleration residency target in MiB (0..=65536).
    pub clas_pool_mib: u32,
    /// Shared vertex/index and streaming residency target in MiB (0..=65536).
    pub geometry_pool_mib: u32,
}
impl Default for MegaGeometrySettings {
    fn default() -> Self {
        Self {
            lod_error_pixels: 1.,
            cluster_triangles: 128,
            cluster_vertices: 128,
            cluster_group_size: 32,
            node_width: 8,
            clas_pool_mib: 2048,
            geometry_pool_mib: 2048,
        }
    }
}
impl MegaGeometrySettings {
    /// # Errors
    /// Reject non-finite or negative error, unsupported layout and pool sizes.
    pub fn validate(&self) -> Result<(), NativeError> {
        if !self.lod_error_pixels.is_finite() || self.lod_error_pixels < 0. {
            return Err(invalid("LOD pixel error must be finite and nonnegative"));
        }
        for (value, min, max, name) in [
            (self.cluster_triangles, 1, 256, "cluster_triangles"),
            (self.cluster_vertices, 3, 256, "cluster_vertices"),
            (self.cluster_group_size, 2, 256, "cluster_group_size"),
            (self.node_width, 2, 64, "node_width"),
            (self.clas_pool_mib, 0, 65536, "clas_pool_mib"),
            (self.geometry_pool_mib, 0, 65536, "geometry_pool_mib"),
        ] {
            if !(min..=max).contains(&value) {
                return Err(invalid(&format!("{name} must be in {min}..={max}")));
            }
        }
        Ok(())
    }

    // meshoptimizer requires multiples of four for both sizes. Split any
    // surplus triangles before publishing labels, including for limits 1..3.
    pub(super) fn meshlet_limits(self, min: usize) -> (usize, usize, usize) {
        let max = (self.cluster_triangles as usize).next_multiple_of(4);
        (self.cluster_vertices as usize, min.min(max), max)
    }

    // The implicit layout expands corners, even for indexed meshes.
    pub(super) fn implicit_width(self) -> u32 {
        self.cluster_triangles
            .min(self.cluster_vertices / 3)
            .min(crate::native::runtime::ray::cluster::TRIANGLES)
    }
}

/// Live managed payloads in bytes. These are not whole-process VRAM readings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MegaGeometryUsage {
    /// Cluster BLAS, CLAS, their templates and persistent pose storage.
    pub clas_bytes: u64,
    /// Managed vertex and index buffers, counted once per allocation.
    pub geometry_bytes: u64,
}

pub(in crate::native) struct State {
    settings: Cell<MegaGeometrySettings>,
    pub clas: Rc<Budget>,
    pub geometry: Rc<Budget>,
}
impl Default for State {
    fn default() -> Self {
        let settings = MegaGeometrySettings::default();
        Self {
            settings: Cell::new(settings),
            clas: Budget::new(settings.clas_pool_mib),
            geometry: Budget::new(settings.geometry_pool_mib),
        }
    }
}
impl NativeContext {
    /// Apply a configuration to this context and its clones. Upload meshes
    /// after changing layout parameters. Pool changes apply to existing
    /// resources on their next use. Pools grow on demand. Zero disables warm
    /// retention. Active and in-flight allocations may exceed their targets.
    /// Explicit face labels take precedence over automatic build parameters.
    /// # Errors
    /// Returns a validation error without changing any setting.
    pub fn set_mega_geometry_settings(
        &self,
        value: MegaGeometrySettings,
    ) -> Result<(), NativeError> {
        value.validate()?;
        let state = &self.mega_geometry;
        state.settings.set(value);
        state.geometry.resize(value.geometry_pool_mib);
        state.clas.resize(value.clas_pool_mib);
        Ok(())
    }
    /// Active settings for newly uploaded meshes.
    #[must_use]
    pub fn mega_geometry_settings(&self) -> MegaGeometrySettings {
        self.mega_geometry.settings.get()
    }
    /// Current buffer residency, including allocations awaiting retirement.
    #[must_use]
    pub fn mega_geometry_usage(&self) -> MegaGeometryUsage {
        MegaGeometryUsage {
            clas_bytes: self.mega_geometry.clas.used(),
            geometry_bytes: self.mega_geometry.geometry.used(),
        }
    }
}

#[test]
fn mega_geometry_settings_defaults_and_validation() {
    let s = MegaGeometrySettings::default();
    assert_eq!(s, serde_json::from_str("{}").unwrap());
    assert_eq!(s.lod_error_pixels, 1.);
    assert_eq!(
        (
            s.cluster_triangles,
            s.cluster_vertices,
            s.cluster_group_size,
            s.node_width
        ),
        (128, 128, 32, 8)
    );
    assert_eq!((s.clas_pool_mib, s.geometry_pool_mib), (2048, 2048));
    for bad in [
        MegaGeometrySettings {
            lod_error_pixels: f32::NAN,
            ..s
        },
        MegaGeometrySettings {
            lod_error_pixels: -0.1,
            ..s
        },
        MegaGeometrySettings {
            cluster_triangles: 0,
            ..s
        },
        MegaGeometrySettings {
            cluster_triangles: 257,
            ..s
        },
        MegaGeometrySettings {
            cluster_vertices: 2,
            ..s
        },
        MegaGeometrySettings {
            cluster_vertices: 257,
            ..s
        },
        MegaGeometrySettings {
            cluster_group_size: 1,
            ..s
        },
        MegaGeometrySettings { node_width: 1, ..s },
        MegaGeometrySettings {
            node_width: 65,
            ..s
        },
        MegaGeometrySettings {
            clas_pool_mib: 65537,
            ..s
        },
        MegaGeometrySettings {
            geometry_pool_mib: 65537,
            ..s
        },
    ] {
        assert!(bad.validate().is_err());
    }
}
