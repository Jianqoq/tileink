"""Export a static evaluated scene for the native Tileink scene player."""
import argparse
import json
import math
from pathlib import Path
import sys
import tempfile

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def mark_open_sheets(scene):
    """Optional import correction for glass surfaces without a closed volume."""
    import bmesh

    for obj in scene.objects:
        if obj.type != 'MESH' or obj.hide_render:
            continue
        for slot in obj.material_slots:
            mat = slot.material
            if not mat or not mat.node_tree:
                continue
            bsdf = next((n for n in mat.node_tree.nodes if n.type == 'BSDF_PRINCIPLED'), None)
            if not bsdf or not bsdf.inputs['Transmission Weight'].default_value or bsdf.inputs['Thin Wall'].default_value:
                continue
            mesh = bmesh.new()
            try:
                mesh.from_mesh(obj.data)
                bmesh.ops.remove_doubles(mesh, verts=mesh.verts[:], dist=1e-6)
                if any(not e.is_manifold for e in mesh.edges):
                    bsdf.inputs['Thin Wall'].default_value = True
            finally:
                mesh.free()


def apply_material_overrides(materials, directories):
    """Apply explicit ray visibility and reconstructed dielectric IOR from RTXPT assets."""
    files = {}
    for directory in directories:
        if not directory.is_dir():
            raise ValueError(f"Missing RTXPT material directory: {directory}")
        for path in directory.glob("*.material.json"):
            files[path.name.casefold()] = path
    matched = excluded = 0
    for mat in materials:
        name = mat.get("RTXPTMaterial", mat.name)
        model = mat.get("RTXPTModel")
        filename = f"{model}.{name}" if model else name
        path = files.get((filename + ".material.json").casefold())
        if not path:
            continue
        data = json.loads(path.read_text(encoding="utf-8-sig"))
        # Specular/gloss is converted to base color and metalness by the
        # asset pipeline. The dielectric reflection of the resulting opaque
        # material uses IoR. Reapplying its old gloss-workflow F0 here would
        # attenuate the very same reflection a second time.
        if data.get("UseSpecularGlossModel") and "IoR" in data and mat.node_tree:
            ior = data["IoR"]
            if type(ior) not in (int, float) or not math.isfinite(ior) or not 1 <= ior <= 1000:
                raise ValueError(f"Invalid IoR in {path}")
            for node in mat.node_tree.nodes:
                if node.type != "BSDF_PRINCIPLED":
                    continue
                inputs = node.inputs
                if any(inputs[k].is_linked for k in ("IOR", "Specular IOR Level", "Transmission Weight")):
                    continue
                if not inputs["Transmission Weight"].default_value:
                    inputs["IOR"].default_value = ior
                    inputs["Specular IOR Level"].default_value = .5
        if "ExcludeFromNEE" not in data:
            continue
        flag = data["ExcludeFromNEE"]
        if not isinstance(flag, bool):
            raise ValueError(f"Invalid ExcludeFromNEE in {path}")
        mat.tileink_guides.exclude_from_nee = flag
        matched += 1
        excluded += int(flag)
    print(f"Matched {matched} RTXPT material policies, {excluded} excluded from direct shadow rays")


class SourceMaterials(tileink.SceneCache):
    """Keep the original model and slot name through evaluated mesh splitting."""

    def lamp(self, obj, matrix):
        kind, emission = super().lamp(obj, matrix)
        if obj.type == 'LIGHT' and obj.data.type in {'SPOT', 'POINT'}:
            # SampleGame derives the analytic sphere radius from the mean
            # length of the light transform axes, in world units.
            if obj.original.name in self.light_nodes:
                if not self.light_nodes[obj.original.name]:
                    emission = [0., 0., 0.]
                params = next(iter(kind.values()))
                params['radius'] = sum(abs(v) for v in matrix.to_scale()) / 3.
                if 'Spot' in kind:
                    params['smooth_spot'] = [1. - params['inner']/params['outer'], 1e-4]
        return kind, emission

    def material(self, obj, mat, images):
        result = super().material(obj, mat, images)
        if result is not None and mat is not None:
            result[0]["source_material"] = (mat.get("RTXPTModel", ""), mat.get("RTXPTMaterial", mat.name))
        return result


def prepare_props(scene_file):
    """Use the untagged initial pose of imported SampleGame collections."""
    from mathutils import Matrix, Quaternion, Vector
    root = scene_file.parent / "SampleGame" / scene_file.stem
    from rtxpt_materials import initial_light_states
    lights = {}
    # glTF Y-up to Blender Z-up. The collection root is the prop transform,
    # separate from the model transform in the original scene.
    up = Matrix.Rotation(math.pi / 2, 4, 'X')
    for path in (root / "props").glob("*.prop.json"):
        name = path.name[:-len(".prop.json")]
        collection = bpy.data.collections.get(name)
        if not collection:
            continue
        prop = json.loads(path.read_text(encoding="utf-8-sig"))
        if prop.get("showOnlyIfTagged"):
            collection.hide_viewport = True
            collection.hide_render = True
            continue
        model = prop.get("modelName", "")
        if Path(model).name != model or "/" in model or chr(92) in model:
            raise ValueError("Invalid model name")
        model_path = root / "models" / (model + ".model.json")
        if model_path.is_file():
            data = json.loads(model_path.read_text(encoding="utf-8-sig"))
            states = initial_light_states(data, prop)
            for lamp in collection.objects:
                if lamp.type != "LIGHT" or not lamp.parent:
                    continue
                key = lamp.parent.name
                if key not in states and key.rpartition('.')[2].isdigit():
                    key = key.rpartition('.')[0]
                if key in states:
                    lights[lamp.name] = states[key]
        keys = prop.get("animation", [])
        start = prop.get("startPose", {})
        obj = collection.objects.get(name)
        if not obj or not keys or keys[0].get("keytime") != 0 or not start:
            continue

        def pose(key):
            x, y, z, w = key.get('rotation', [0., 0., 0., 1.])
            scale = key.get('scaling', 1.)
            return Matrix.LocRotScale(Vector(key['translation']), Quaternion((w, x, y, z)).normalized(),
                                       Vector(scale if isinstance(scale, list) else [scale]*3))

        # Preserve the model-to-prop transform already applied by Blender.
        delta = up @ pose(keys[0]) @ pose(start).inverted() @ up.inverted()
        obj.matrix_world = delta @ obj.matrix_world
    bpy.context.view_layer.update()
    return lights


def capture_render_graph(scene, cache, size):
    """Let Blender evaluate the active layer with final visibility and modifiers."""
    frames = []
    errors = []

    class PlayerExport(bpy.types.RenderEngine):
        bl_idname = "TILEINK_PLAYER_EXPORT"
        bl_label = "Tileink scene export"
        bl_use_preview = False
        bl_use_shading_nodes_custom = False

        def render(self, depsgraph):
            try:
                if depsgraph.mode != 'RENDER':
                    raise ValueError("Expected a final render dependency graph")
                camera = tileink.camera_for(depsgraph.scene_eval, depsgraph, size)
                frames.append(cache.export(depsgraph, camera, size))
            except Exception as exc:
                # Blender normally logs callback exceptions without making
                # the calling Python script fail.
                errors.append(exc)

    render = scene.render
    old = render.engine, render.use_compositing, render.use_sequencer
    layer = bpy.context.view_layer.name
    bpy.utils.register_class(PlayerExport)
    try:
        render.engine = PlayerExport.bl_idname
        render.use_compositing = render.use_sequencer = False
        bpy.ops.render.render(layer=layer, write_still=False)
        if errors:
            raise errors[0]
        if len(frames) != 1:
            raise ValueError("Expected exactly one rendered scene layer")
        return frames[0]
    finally:
        render.engine, render.use_compositing, render.use_sequencer = old
        bpy.utils.unregister_class(PlayerExport)


def export(args):
    dst = args.folder.resolve()
    if args.max_texture_edge < 0:
        raise ValueError("Use a positive texture edge or zero for original textures")
    if dst.exists() and any(dst.iterdir()):
        raise ValueError(f"Choose an empty output directory: {dst}")
    scene = bpy.context.scene
    if not scene.camera:
        raise ValueError("Set an active perspective camera before exporting")
    if args.max_texture_edge:
        for image in bpy.data.images:
            if image.source != 'FILE' or image.type != 'IMAGE' or image.file_format in {'OPEN_EXR', 'HDR'}:
                continue
            w, h = image.size
            if max(w, h) > args.max_texture_edge:
                scale = args.max_texture_edge / max(w, h)
                image.scale(max(1, round(w*scale)), max(1, round(h*scale)))
    if args.rtxpt_materials:
        apply_material_overrides(bpy.data.materials, args.rtxpt_materials)
    if args.open_sheets:
        mark_open_sheets(scene)
    dst.mkdir(parents=True, exist_ok=True)

    scene.tileink.samples = 1
    scene.tileink.bounces = args.max_bounces
    scene.tileink.filter = "RR_RTXPT_F" if args.rr else "Off"
    scene.tileink.path_roulette = args.roulette
    scene.tileink.trace_percent = str(args.trace_percent)
    scene.tileink.cache = 'Off'
    scene.tileink.sharc = False
    scene.tileink.ray_geometry, scene.tileink.tlas_mode = 'Tileink', 'Standard'
    scene.tileink.lod_mode = 'Original'
    size = [scene.render.resolution_x, scene.render.resolution_y]

    def capture(cache):
        if args.render_graph:
            return capture_render_graph(scene, cache, size)
        graph = bpy.context.evaluated_depsgraph_get()
        return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)

    if args.rtxpt_scene:
        from rtxpt_materials import import_scene, package_files
        # Blender and the source library may supply different versions of
        # the same asset. Only publish buffers referenced by the final frame.
        with tempfile.TemporaryDirectory(dir=dst) as temp:
            stage = Path(temp)
            cache = SourceMaterials(stage)
            cache.light_nodes = prepare_props(args.rtxpt_scene)
            frame = capture(cache)
            if frame.get("gpu_poses"):
                raise ValueError("Bake simulation geometry before exporting a static scene")
            import_scene(frame, stage, args.rtxpt_scene)
            for path in list(package_files(stage, frame)):
                path.rename(dst / path.name)
    elif args.render_graph and not args.rtxpt_materials and getattr(args, "static_materials", True):
        from tileink.static_materials import StaticCache, baked_fields
        cache = StaticCache(dst)
        with baked_fields(scene, args.max_texture_edge, cache.warnings):
            frame = capture(cache)
    else:
        cache = tileink.SceneCache(dst)
        frame = capture(cache)
    frame["display_exposure"] = args.exposure
    if args.exposure is None:
        frame["display_exposure"] = scene.view_settings.exposure if args.auto_exposure is None else 0.
    frame["display"] = {"tone_map": args.tone_map, "auto_exposure": args.auto_exposure}
    if frame.get("gpu_poses"):
        raise ValueError("Bake simulation geometry before exporting a static scene")
    for warning in sorted(cache.warnings):
        print(warning)
    # The player reads one evaluated pose. Keep indexed topology, without
    # allocating live deformation streams for meshes that cannot change.
    if args.render_graph:
        for obj in frame["objects"]:
            obj.pop("pose", None)
    del cache
    manifest = dst / 'scene.json'
    # Do not hold a second copy of a large instance list as a single string.
    objects = frame.pop("objects")
    encode = json.JSONEncoder(allow_nan=False, separators=(',', ':')).encode
    with manifest.open("w", encoding="utf-8") as stream:
        stream.write(encode(frame)[:-1] + ',"objects":[')
        for start in range(0, len(objects), 2048):
            if start:
                stream.write(",")
            stream.write(encode(objects[start:start + 2048])[1:-1])
        stream.write("]}")
    print(f"Saved {manifest} ({len(objects)} instances, {len(frame['images'])} textures, {len(frame['lights'])} lights)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--render-graph", action="store_true",
                        help="Evaluate render visibility and modifiers for a static snapshot")
    parser.add_argument("--static-materials", action=argparse.BooleanOptionalAction, default=True,
                        help="Recover procedural base colors for local render-graph snapshots")
    parser.add_argument("--tone-map", choices=("Aces", "Hable"), default="Aces",
                        help="SDR display curve for the native viewport")
    parser.add_argument("--auto-exposure", type=float, nargs=2, metavar=("MIN", "MAX"),
                        help="Meter in the native player with these stop limits")
    parser.add_argument("--exposure", type=float,
                        help="Fixed exposure or automatic exposure compensation in stops")
    parser.add_argument("--max-bounces", type=int, choices=range(33), default=6, metavar="0..32")
    parser.add_argument("--roulette", action=argparse.BooleanOptionalAction, default=True)
    parser.add_argument("--trace-percent", type=int, choices=(100, 75, 50, 25), default=100,
                        help="Percent of pixels tracing lighting per frame with --rr")
    parser.add_argument("--rr", action="store_true", help="Default to RR preset F instead of RAW")
    sources = parser.add_mutually_exclusive_group()
    sources.add_argument("--rtxpt-scene", type=Path,
                         help="Import source materials, BC7 mip chains and stepped emission from local scene JSON")
    sources.add_argument("--rtxpt-materials", type=Path, action="append",
                        help="Import ExcludeFromNEE and reconstructed SpecGloss dielectric IOR. Repeat for scene overrides")
    parser.add_argument("--open-sheets", action="store_true", help="Mark glass on open meshes as thin-walled")
    parser.add_argument("--max-texture-edge", type=int, default=0, help="Limit LDR texture dimensions in memory")
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    if options.trace_percent != 100 and not options.rr:
        parser.error("--trace-percent below 100 requires --rr")
    if options.auto_exposure is not None:
        lo, hi = options.auto_exposure
        if not (math.isfinite(lo) and math.isfinite(hi) and lo <= hi):
            parser.error("Automatic exposure needs finite ordered limits")
    if options.exposure is not None and not -20 <= options.exposure <= 20:
        parser.error("Exposure must be between -20 and 20 stops")
    tileink.register()
    try:
        export(options)
    finally:
        tileink.unregister()
