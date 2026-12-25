#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "Test setup and assertions abort on failure; production builds are checked separately"
    )
)]
mod canvas;
mod canvas_surface;
#[path = "../build/hex.rs"]
mod hex;
mod pixel_grid;
mod profile;
mod render;
mod retained_scene;
mod shared;
mod svg;
mod text;

pub use shared::gpu_constants::TILE_SIZE;
pub use shared::shader::{
    ProgramBrush, ShaderBinding, ShaderBindingKind, ShaderConfig, ShaderConfigDescriptor,
    ShaderDispatch, ShaderError, ShaderExtent, ShaderInput, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderProgram, ShaderResource, ShaderResourceKind, ShaderSampler,
    ShaderSources, ShaderTextureFormat,
};
pub const TILE_SCALE: f32 = 1.0 / TILE_SIZE as f32;
pub const BLOCK_SIZE: u32 = 16 * 16;

pub use canvas::{Canvas, DrawBatch, DrawId, RetainedNodeId};
pub(crate) use canvas::{NodeRevision, PersistentLayerKey};
pub use canvas_surface::{CanvasSurface, InvalidCanvasSurface};
pub use cosmic_text::{
    Align as TextAlign, Attrs as TextAttrs, CacheKeyFlags as TextCacheKeyFlags,
    Family as TextFamily, FontSystem as TextFontSystem, Stretch as TextStretch, Style as TextStyle,
    Weight as TextWeight, Wrap as TextWrap,
};
pub use pixel_grid::{PixelGrid, uniform_axis_scale};
pub use profile::FrameProfile;
pub use render::incremental::{
    FullRedrawReason, IncrementalOutputMode, IncrementalRenderConfig, IncrementalRenderMode,
    IncrementalRenderStats, ScrollReuse,
};
pub use render::output::ExternalTextureHistoryId;
pub use retained_scene::{
    RetainedChildBranch, RetainedLayerDescriptor, RetainedParent, RetainedScene,
    RetainedSceneError, RetainedSceneTransaction, SceneVersion,
};
pub use shared::{
    bounds::Bounds,
    brush::{
        Brush, MeshGradient, MeshGradientError, MeshInterpolation, PatternBrush, PatternSampling,
    },
    fill::FillRule,
    image::{Image, ImageSaveError},
    image_resource::ImageKey,
    layer::{
        filter::{
            BlurDownsampleFilter, BlurSampling, BlurUpsampleFilter, CompositeOperator,
            ConvolveEdgeMode, ConvolveMatrix, DiffuseLighting, Filter, FilterInput,
            FilterPrimitive, FilterPrimitiveKind, LightSource, MorphologyOperator, ProgressiveBlur,
            ProgressiveBlurQuality, RectLiquidGlass, SpecularLighting,
        },
        mask::{Mask, MaskKind},
        region::Region,
    },
    sdf::{
        Sdf, SdfShadow,
        arc::{ArcShadow as SdfArcShadow, Rc as SdfArc},
        callout::{
            Callout as SdfCallout, CalloutShadow as SdfCalloutShadow,
            CalloutSide as SdfCalloutSide, CalloutStroke as SdfCalloutStroke,
            CalloutTail as SdfCalloutTail,
        },
        candlestick::CandleStick,
        checkerboard::Checkerboard as SdfCheckerboard,
        circle::{
            Circle as SdfCircle, CircleShadow as SdfCircleShadow, CircleStroke as SdfCircleStroke,
        },
        line::{
            DashLine as SdfDashLine, Line as SdfLine, LineCap as SdfLineCap,
            LineShadow as SdfLineShadow,
        },
        rect::{
            Radius, Rect as SdfRect, RectShadow as SdfRectShadow, RectStroke as SdfRectStroke,
            StrokeWidths,
        },
        shadow::ShadowOptions,
        star::{Star as SdfStar, StarStroke as SdfStarStroke},
        triangle::Triangle as SdfTriangle,
    },
};
pub use svg::{SvgError, SvgOptions};
pub use text::{
    TextCompositeMode, TextContext, TextLayout, TextLayoutOptions, TextLayoutRun,
    TextRasterOptions, TextSubpixelMode,
};
pub use text::{
    TextLinePlacement, text_hit, text_hit_runs, text_layout_runs, text_layout_runs_by,
    text_layout_runs_from, text_layout_runs_with_placement,
};

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
mod native;
#[cfg(tileink_native_runtime)]
pub use native::NativeGpuTiming;
#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
pub use native::{
    BackendUnavailable, BackendUnavailableReason, NativeBackend, NativeCapabilities, NativeContext,
    NativeContextOptions, NativeError, NativeImageSubmission, NativeMemory, NativeRenderTarget,
    NativeRenderer, NativeShaderArtifact, NativeSubmission, NativeTexture, PassResources,
    ResourceKey, SHADER_ARTIFACTS as NATIVE_SHADER_ARTIFACTS,
};

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
pub use native::interop as native_interop;

#[cfg(any(feature = "dx12", feature = "vulkan", feature = "metal"))]
pub use native::{NativeTargetState, NativeTargetSubmission, NativeTargetUse};

mod backend_features;

#[cfg(tileink_native_runtime)]
pub use native::graph::{GraphPass, GraphResource, GraphStage, PassBindings, RenderGraph};
#[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
pub use native::runtime::allocations::{
    AllocationKind, AllocationSnapshot, NativeAllocation, NativeAllocationTracker,
};
#[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
pub use native::runtime::profile::{GpuPassProfile, GpuResourceUse, GpuSubmissionProfile};
#[cfg(all(tileink_native_runtime, any(feature = "dx12", feature = "vulkan")))]
pub use native::runtime::warmup::PipelineWarmupProgress;
#[cfg(tileink_native_runtime)]
pub use native::scene3d;
#[cfg(tileink_native_runtime)]
pub use native::{NativeShaderBatch, NativeShaderResource, TextureContent};
