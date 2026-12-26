"""Tileink's Blender RenderEngine, backed by a persistent native renderer."""
from concurrent.futures import ThreadPoolExecutor
import math
import time

import bpy
from bpy.props import BoolProperty, EnumProperty, FloatProperty, IntProperty, PointerProperty, StringProperty
from bpy.app.handlers import persistent

from .poses import (GpuPose as GpuPose, register_pose_provider as register_pose_provider,
                    unregister_pose_provider as unregister_pose_provider)
from .scene import SceneCache, columns, roulette_available, sparse_lighting_available
from .worker import Worker


def choices(*names):
    return [(n, n, "") for n in names]


def update_settings(settings, _context):
    # Custom RNA edits alone do not refresh the evaluated scene. Keep
    # animated settings on the depsgraph and invalidate only the scene ID.
    settings.id_data.update_tag()


class Settings(bpy.types.PropertyGroup):
    backend: EnumProperty(update=update_settings, name="Backend", items=[("dx12", "DX12", ""), ("vulkan", "Vulkan", "")])
    ray_geometry: EnumProperty(
        name="Ray geometry", update=update_settings, default="Tileink",
        items=[
            ("Tileink", "Tileink (Nanite-style)", "Keep Tileink geometry selection and standard triangle BLAS"),
            ("RtxMegaGeometry", "RTX Mega Geometry", "Require native NVIDIA ray-tracing clusters at the same mesh detail"),
        ],
    )
    tlas_mode: EnumProperty(
        name="Top level", update=update_settings, default="Standard",
        items=[
            ("Standard", "TLAS", "Standard top-level acceleration structure"),
            ("Partitioned", "PTLAS", "Require native partitions for sparse instance updates in large scenes"),
        ],
    )
    lod_mode: EnumProperty(
        name="Geometry detail", update=update_settings, default="Original",
        items=[
            ("Original", "Original (no LOD)", "Keep the original triangles for the camera and all rays"),
            ("Continuous", "Continuous LOD", "Share complete refinement groups between raster and ray tracing"),
        ],
    )
    lod_error_pixels: FloatProperty(
        name="LOD error (px)", default=1.0, min=0.0, max=20.0, precision=3, update=update_settings,
        description="Projected geometric tolerance for automatic groups. Zero keeps original geometry",
    )
    lod_cache_mib: IntProperty(
        name="Idle LOD cache (MiB)", default=64, min=0, max=65536, update=update_settings,
        description="Keep unused geometry pages and their static acceleration structures. Never reduce active detail",
    )
    cluster_source: EnumProperty(
        name="Cluster source", update=update_settings, default="Mesh",
        items=[
            ("Mesh", "Face IDs or automatic", "Use the named integer face attribute where present"),
            ("Auto", "Automatic", "Group spatially close triangles from bind positions"),
            ("Fixed", "Fixed size", "Group consecutive triangles within each material"),
        ],
    )
    cluster_attribute: StringProperty(
        name="Face ID attribute", update=update_settings, default="tileink_cluster",
        description="Faces with the same nonnegative integer form one cluster per material",
    )
    # The original Fixed control was saved as cluster_size in .blend files.
    # Keep that storage and its RNA accessor for existing files and scripts.
    cluster_size: IntProperty(
        update=update_settings, default=128, min=1, max=256, options={"HIDDEN", "ANIMATABLE"},
    )
    cluster_triangles: IntProperty(
        name="Cluster triangles", default=128, min=1, max=256,
        get=lambda self: self.cluster_size,
        set=lambda self, value: setattr(self, "cluster_size", value),
        description="Maximum triangles in an automatic or fixed cluster. Authored face IDs take priority",
    )
    cluster_vertices: IntProperty(
        name="Cluster vertices", default=128, min=3, max=256, update=update_settings,
        description="Maximum vertices in an automatic or fixed cluster",
    )
    cluster_group_size: IntProperty(
        name="Cluster group size", default=32, min=2, max=256, update=update_settings,
        description="Target number of clusters simplified together for continuous LOD",
    )
    node_width: IntProperty(
        name="Node width", default=8, min=2, max=64, update=update_settings,
        description="Maximum children per node in the shared LOD traversal tree",
    )
    clas_pool_mib: IntProperty(
        name="CLAS pool (MiB)", default=2048, min=0, max=65536, update=update_settings,
        description="Cluster acceleration residency target. Zero disables idle retention",
    )
    geometry_pool_mib: IntProperty(
        name="Geometry pool (MiB)", default=2048, min=0, max=65536, update=update_settings,
        description="Vertex and index residency target. Required geometry can exceed this limit",
    )
    samples: IntProperty(update=update_settings, name="Samples", default=1, min=1, max=4096)
    bounces: IntProperty(update=update_settings, name="Max bounces", default=6, min=0, max=32)
    path_roulette: BoolProperty(
        name="Russian roulette", default=False, update=update_settings,
        description="Randomly terminate weak paths after the first indirect hit and reweight survivors. "
                    "Can increase noise. Requires Path and 2+ bounces. Radiance cache seeds skip roulette",
    )
    roulette_threshold: FloatProperty(
        name="Survival threshold", default=0.25, min=0.0001, max=1.0, precision=6,
        update=update_settings,
        description="Continue all paths at or above this throughput. "
                    "Lower values keep more indirect samples and cost more GPU time",
    )
    trace_percent: EnumProperty(
        name="Lighting pixels", default="100", update=update_settings,
        description="Trace lighting on this share of pixels per frame. RR guides stay at native resolution",
        items=[
            ("100", "100% (Full)", "Trace lighting at every pixel", 0),
            ("75", "75%", "Trace three of four pixels in each quad", 1),
            ("50", "50%", "Trace one pixel in each horizontal pair", 2),
            ("25", "25%", "Trace one pixel per quad. Fine detail can flicker in motion", 3),
        ],
    )
    filter: EnumProperty(
        name="Ray filter", update=update_settings,
        # Keep the saved RTXPT values. Retired IDs must not select a different model.
        items=[
            ("Off", "Off", "Raw path tracing", 0),
            ("RR_RTXPT", "RR 路 RTXPT", "Use RTXPT guides and the default RR model", 5),
            ("RR_RTXPT_F", "RR 路 RTXPT (F)", "Use RTXPT guides and RR preset F", 6),
        ],
    )
    cache: EnumProperty(
        update=update_settings, name="ORCA", default="Off",
        # Preserve serialized identifiers. Retired numeric values must never activate reuse.
        items=[
            ("Off", "Off", "Disable same-frame reuse", 0),
            ("Orca", "ORCA (experimental)", "Share diffuse path tails within one frame. Requires Path, 1 SPP and at least two bounces", 3),
        ],
    )
    # Keep the original enum as the single source of truth for older .blend files.
    orca: BoolProperty(
        name="ORCA", description="Reuse diffuse light within this frame",
        get=lambda self: self.cache == "Orca",
        set=lambda self, enabled: setattr(self, "cache", "Orca" if enabled else "Off"),
    )
    sharc: BoolProperty(
        name="SHaRC", default=False, update=update_settings,
        description="Reuse world-space indirect light across frames. Can run alongside ORCA",
    )
    nrc: BoolProperty(
        name="NVIDIA NRC", default=False, update=update_settings,
        description="Use optional RTXGI online training. Trace normally if the device or library is unavailable",
    )
    orca_seed_percent: FloatProperty(
        name="ORCA seed pixels", subtype="PERCENTAGE",
        description="Percentage of pixels used to seed this frame. Misses trace full paths. 100% bypasses reuse",
        default=6.25, min=0.0001, max=100.0, precision=4, update=update_settings,
    )
    orca_voxel_size: FloatProperty(
        name="ORCA cell size", subtype="DISTANCE",
        description="Smallest world-space cell edge. Larger cells increase sharing and may blur indirect light",
        default=0.0625, min=0.000001, soft_max=1.0, precision=6, update=update_settings,
    )


class MaterialGuides(bpy.types.PropertyGroup):
    dominant: EnumProperty(name="Dominant bounce", items=choices("Auto", "Surface", "Reflection", "Transmission"),
                           update=update_settings)
    block_motion: EnumProperty(name="Block motion at surface", items=choices("Off", "AutoLow", "AutoHigh", "Full"),
                               update=update_settings)
    exclude: BoolProperty(name="Exclude from path decomposition", update=update_settings)
    exclude_from_nee: BoolProperty(
        name="Ignore for direct light shadows",
        description="Let direct light bypass this cover. Can add energy, including through opaque surfaces",
        default=False, update=update_settings,
    )


class GuidePanel(bpy.types.Panel):
    bl_label = "Tileink 路 Direct light and RTXPT guides"
    bl_idname = "MATERIAL_PT_tileink_guides"
    bl_space_type = "PROPERTIES"
    bl_region_type = "WINDOW"
    bl_context = "material"

    @classmethod
    def poll(cls, context):
        return context.engine == "TILEINK" and context.material is not None

    def draw(self, context):
        guides = context.material.tileink_guides
        self.layout.prop(guides, "exclude_from_nee")
        if not context.scene.tileink.filter.startswith("RR_RTXPT"):
            return
        self.layout.prop(guides, "exclude")
        column = self.layout.column()
        column.enabled = not guides.exclude
        column.prop(guides, "dominant")
        column.prop(guides, "block_motion")


class RenderPanel(bpy.types.Panel):
    bl_label = "Tileink"
    bl_idname = "RENDER_PT_tileink"
    bl_space_type = "PROPERTIES"
    bl_region_type = "WINDOW"
    bl_context = "render"

    @classmethod
    def poll(cls, context):
        return context.engine == "TILEINK"

    def draw(self, context):
        settings = context.scene.tileink
        for key in ("backend", "ray_geometry"):
            self.layout.prop(settings, key)
        if settings.ray_geometry == "RtxMegaGeometry":
            self.layout.prop(settings, "cluster_source")
            if settings.cluster_source == "Mesh":
                self.layout.prop(settings, "cluster_attribute")
        self.layout.prop(settings, "tlas_mode")
        self.layout.prop(settings, "lod_mode")
        rtx = settings.ray_geometry == "RtxMegaGeometry"
        continuous = settings.lod_mode == "Continuous"
        if rtx or continuous:
            section = self.layout.box()
            section.label(text="Tileink Mega Geometry")
            if continuous:
                section.prop(settings, "lod_error_pixels")
            section.prop(settings, "cluster_triangles")
            section.prop(settings, "cluster_vertices")
            if continuous:
                section.prop(settings, "cluster_group_size")
                section.prop(settings, "node_width")
            if rtx:
                section.prop(settings, "clas_pool_mib")
            section.prop(settings, "geometry_pool_mib")
            if continuous:
                section.prop(settings, "lod_cache_mib")
            if rtx and settings.cluster_source != "Auto":
                section.label(text="Explicit groups keep original detail", icon="INFO")
        for key in ("samples", "bounces", "filter"):
            self.layout.prop(settings, key)
        caches = self.layout.row(align=True)
        caches.enabled = not settings.nrc
        caches.prop(settings, "orca")
        caches.prop(settings, "sharc")
        neural = self.layout.row()
        neural.enabled = settings.nrc or not (settings.orca or settings.sharc)
        neural.prop(settings, "nrc")
        row = self.layout.row()
        row.enabled = sparse_lighting_available(settings)
        row.prop(settings, "trace_percent")
        if settings.trace_percent != "100" and not sparse_lighting_available(settings):
            self.layout.label(text="Using 100%. Requires RR, 1 SPP and cache Off", icon="INFO")
        row = self.layout.row()
        row.enabled = roulette_available(settings)
        row.prop(settings, "path_roulette")
        if settings.path_roulette and roulette_available(settings):
            self.layout.prop(settings, "roulette_threshold")
        if settings.cache == "Orca":
            self.layout.prop(settings, "orca_seed_percent")
            if settings.orca_seed_percent < 100.0:
                self.layout.prop(settings, "orca_voxel_size")
            else:
                self.layout.label(text="100% bypasses ORCA")
        if settings.nrc or settings.sharc or (settings.orca and settings.orca_seed_percent < 100.0):
            if settings.samples != 1 or settings.bounces < 2:
                self.layout.label(text="Requires Path, 1 SPP, 2+ bounces", icon="ERROR")


def camera_for(scene, graph, size):
    cam = scene.camera
    if not cam or cam.data.type != "PERSP" or cam.data.shift_x or cam.data.shift_y:
        raise ValueError("Use a centered perspective camera")
    r = scene.render
    projection = cam.calc_matrix_camera(graph, x=size[0], y=size[1],
                                        scale_x=r.pixel_aspect_x, scale_y=r.pixel_aspect_y)
    if r.pixel_aspect_x != r.pixel_aspect_y or r.use_border:
        raise ValueError("Tileink requires square pixels and a full frame")
    return dict(view=columns(cam.matrix_world.normalized().inverted()),
                fov=2 * math.atan(1 / projection[1][1]),
                near=cam.data.clip_start, far=cam.data.clip_end)


def view_camera(context):
    rv = context.region_data
    if not rv.is_perspective:
        raise ValueError("Switch to perspective view to preview Tileink")
    return dict(view=columns(rv.view_matrix), fov=2 * math.atan(1 / rv.window_matrix[1][1]),
                near=context.space_data.clip_start, far=context.space_data.clip_end)


# Blender normally destroys RenderEngine between animation frames. Only
# completed workers may move between engines. Viewports and stills stay private.
_animation_sessions = {}


@persistent
def _end_animation(scene, *_):
    for key in list(_animation_sessions):
        if scene is None or key[0] == scene.original.session_uid:
            worker, _, pool, _ = _animation_sessions.pop(key)
            worker.close()
            pool.shutdown(wait=True)


class TileinkEngine(bpy.types.RenderEngine):
    bl_idname = "TILEINK"
    bl_label = "Tileink"
    bl_use_preview = False
    bl_use_shading_nodes_custom = False

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.worker = None
        self.pool = None
        self.pending = None
        self.texture = None
        self.last_view = None
        self.dirty = True

    def close(self):
        if self.worker is not None:
            self.worker.close(self.pending)
            self.worker = None
        if self.pool is not None:
            self.pool.shutdown(wait=True)
            self.pool = None
        self.pending = None
        self.last_view = None

    def __del__(self):
        self.close()

    def ensure(self, graph):
        backend = graph.scene_eval.tileink.backend
        if not self.worker or self.worker.backend != backend:
            self.close()
            self.worker = Worker(backend)
            self.cache = SceneCache(self.worker.root)
            self.pool = ThreadPoolExecutor(max_workers=1)

    def start(self, graph, camera, size, *, single_frame=False):
        request = self.cache.export(graph, camera, size)
        request["single_frame"] = single_frame
        for message in sorted(self.cache.warnings):
            self.report({"WARNING"}, message)
        self.worker.start(request, reuse_unchanged=True)
        # Only pipe I/O and NumPy in the background. Never pass bpy data.
        self.pending = self.pool.submit(self.worker.receive)

    def render(self, depsgraph):
        scene = depsgraph.scene_eval
        r = scene.render
        size = [max(1, n * r.resolution_percentage // 100) for n in (r.resolution_x, r.resolution_y)]
        try:
            camera = camera_for(scene, depsgraph, size)
            settings = scene.tileink
            temporal = settings.samples == 1 and settings.cache == "Off"
            sequence = self.is_animation and (settings.filter != "Off" or temporal)
            continuous = False
            if self.is_animation:
                key = (scene.original.session_uid, depsgraph.view_layer.name, scene.tileink.backend)
                previous = _animation_sessions.pop(key, None)
                if previous:
                    self.close()
                    self.worker, self.cache, self.pool, stamp = previous
                    continuous = stamp == (scene.frame_current, scene.camera.original.session_uid)
                    sequence |= any(p.last_step is not None for p in self.cache.programs.values())
            self.ensure(depsgraph)
            self.cache.invalidate(depsgraph)
            if not continuous:
                self.cache.reset = True
            self.update_stats("Tileink", "Rendering")
            self.start(depsgraph, camera, size, single_frame=not sequence)
            while not self.pending.done():
                if self.test_break():
                    self.close()
                    return
                time.sleep(.01)
            pixels, _ = self.pending.result()
            self.pending = None
            result = self.begin_result(0, 0, *size)
            try:
                result.layers[0].passes["Combined"].rect = pixels.reshape(-1, 4)
            except Exception:
                self.end_result(result, cancel=True)
                raise
            self.end_result(result)
            self.update_progress(1.)
            if self.is_animation and (sequence or any(p.last_step is not None for p in self.cache.programs.values())):
                stamp = (scene.frame_current + 1, scene.camera.original.session_uid)
                _animation_sessions[key] = self.worker, self.cache, self.pool, stamp
                self.worker = self.cache = self.pool = None
        except Exception as error:
            self.close()
            self.report({"ERROR"}, str(error))

    def view_update(self, context, depsgraph):
        if self.worker:
            self.cache.invalidate(depsgraph)
        self.dirty = True
        self.tag_redraw()

    def view_draw(self, context, depsgraph):
        import gpu
        from gpu_extras.presets import draw_texture_2d
        try:
            self.ensure(depsgraph)
            if self.pending and self.pending.done():
                pixels, _ = self.pending.result()
                self.pending = None
                height, width, _ = pixels.shape
                buf = gpu.types.Buffer("FLOAT", pixels.size, pixels.ravel())
                self.texture = gpu.types.GPUTexture((width, height), format="RGBA32F", data=buf)
            size = [context.region.width, context.region.height]
            view = view_camera(context)
            if not self.pending and (self.dirty or self.last_view != (view, size)):
                self.start(depsgraph, view, size)
                self.last_view = view, size
                self.dirty = False
            if self.texture:
                self.bind_display_space_shader(depsgraph.scene_eval)
                try:
                    draw_texture_2d(self.texture, (0, 0), *size)
                finally:
                    self.unbind_display_space_shader()
            if self.pending:
                self.tag_redraw()
        except Exception as error:
            self.close()
            self.texture = None
            self.update_stats("Tileink", str(error))


def register():
    for cls in (Settings, MaterialGuides, TileinkEngine, RenderPanel, GuidePanel):
        bpy.utils.register_class(cls)
    bpy.types.Scene.tileink = PointerProperty(type=Settings)
    bpy.types.Material.tileink_guides = PointerProperty(type=MaterialGuides)
    for event in ("render_init", "render_complete", "render_cancel"):
        getattr(bpy.app.handlers, event).append(_end_animation)


def unregister():
    for event in ("render_init", "render_complete", "render_cancel"):
        getattr(bpy.app.handlers, event).remove(_end_animation)
    _end_animation(None)
    del bpy.types.Scene.tileink
    del bpy.types.Material.tileink_guides
    for cls in (GuidePanel, RenderPanel, TileinkEngine, MaterialGuides, Settings):
        bpy.utils.unregister_class(cls)
