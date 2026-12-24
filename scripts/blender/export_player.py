"""Export a static evaluated scene for the native Tileink scene player."""
import argparse
import json
import math
from pathlib import Path
import sys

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
    if args.open_sheets:
        mark_open_sheets(scene)
    dst.mkdir(parents=True, exist_ok=True)
    scene.tileink.mode = "Path"
    scene.tileink.samples = 1
    scene.tileink.bounces = 6
    scene.tileink.filter = "RR_RTXPT_F" if args.rr else "Off"
    scene.tileink.path_roulette = scene.tileink.restir_pt = False
    scene.tileink.nee_at = args.nee_at
    scene.tileink.cache = 'Off'
    scene.tileink.ray_geometry, scene.tileink.tlas_mode = 'Tileink', 'Standard'
    scene.tileink.lod_mode = 'Original'
    graph = bpy.context.evaluated_depsgraph_get()
    cache = tileink.SceneCache(dst)
    size = [scene.render.resolution_x, scene.render.resolution_y]
    frame = cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)
    frame["display_exposure"] = args.exposure
    if args.exposure is None:
        frame["display_exposure"] = scene.view_settings.exposure if args.auto_exposure is None else 0.
    frame["display"] = {"tone_map": args.tone_map, "auto_exposure": args.auto_exposure}
    if frame.get("gpu_poses"):
        raise ValueError("Bake simulation geometry before exporting a static scene")
    for warning in sorted(cache.warnings):
        print(warning)
    manifest = dst / 'scene.json'
    manifest.write_text(json.dumps(frame, allow_nan=False, separators=(',', ':')), encoding='utf-8')
    print(f"Saved {manifest} ({len(frame['objects'])} instances, {len(frame['images'])} textures, {len(frame['lights'])} lights)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--tone-map", choices=("Aces", "Hable"), default="Aces",
                        help="SDR display curve for the native viewport")
    parser.add_argument("--auto-exposure", type=float, nargs=2, metavar=("MIN", "MAX"),
                        help="Meter in the native player with these stop limits")
    parser.add_argument("--exposure", type=float,
                        help="Fixed exposure or automatic exposure compensation in stops")
    parser.add_argument("--nee-at", action="store_true", help="Use two-level adaptive light sampling")
    parser.add_argument("--rr", action="store_true", help="Default to RR preset F instead of RAW")
    parser.add_argument("--open-sheets", action="store_true", help="Mark glass on open meshes as thin-walled")
    parser.add_argument("--max-texture-edge", type=int, default=0, help="Limit LDR texture dimensions in memory")
    options = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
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
