"""Build an original, self-contained tree study with Blender 5.3 in background mode.

blender --factory-startup -b --python-exit-code 1 -P author.py -- --output Trees.blend
This script clears the temporary authoring scene. Never execute inside a working file.
"""

import argparse
import json
from pathlib import Path
import sys
import time
import bpy
import numpy as np
from mathutils import Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
from form import Tree
from surfaces import leaves
from wind import wind_graph, attach, growth_graph, grow_shape, follow
from bark import read_maps, bark_shader, shoot_shader, unite, cut_surface
from sculpt import union
from meadow import plant
from outdoors import outdoor, analytic
from copse import woodlot


PLOTS = [("Oak", -8.75, 0.48), ("Pine", 0.0, 1.12), ("Willow", 8.23, 0.0)]


def collection(parent, name):
    c = bpy.data.collections.new(name)
    parent.children.link(c)
    return c


def object_for(c, name, mesh):
    obj = bpy.data.objects.new(name, mesh)
    c.objects.link(obj)
    return obj


def mesh_for(name, v, f, uv=None, smooth=True):
    v = np.ascontiguousarray(v, "f")
    f = np.ascontiguousarray(f, "i")
    mesh = bpy.data.meshes.new(name)
    mesh.vertices.add(len(v))
    mesh.vertices.foreach_set("co", v.ravel())
    mesh.loops.add(f.size)
    mesh.loops.foreach_set("vertex_index", f.ravel())
    mesh.polygons.add(len(f))
    mesh.polygons.foreach_set("loop_start", np.arange(0, f.size, 3, dtype="i"))
    mesh.update(calc_edges=True)
    if smooth:
        mesh.polygons.foreach_set("use_smooth", np.ones(len(f), "?"))
    if uv is not None:
        assert uv.shape == (len(f), 3, 2)
        tex = mesh.uv_layers.new(name="Flow UV", do_init=False)
        tex.data.foreach_set("uv", np.ascontiguousarray(uv, "f").ravel())
    return mesh


def attr(mesh, name, values):
    vec = values.ndim == 2
    buf = mesh.attributes.new(name=name, type="FLOAT_VECTOR" if vec else "FLOAT", domain="POINT")
    buf.data.foreach_set("vector" if vec else "value", np.ascontiguousarray(values, "f").ravel())


def grow(parent, growth, wind, kind, x, y, seed, draft, variation, macro):
    tag = {"Oak": "01  •  Oak", "Willow": "03  •  Willow", "Pine": "02  •  Pine"}[kind]
    c = collection(parent, tag)
    field, maps = read_maps(kind, Path(__file__).resolve().parent / "maps")
    src = Tree(kind, seed, 0.45 if draft else 1.0)
    tree = src.build()
    assert np.isfinite(tree.vertices).all() and np.isfinite(tree.uv).all()
    for idx in np.array_split(tree.triangles, 32):
        q = tree.vertices[idx]
        assert np.all(np.linalg.norm(np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0]), axis=1) > 1.0e-12)
    # The root system, bole, primary scaffold and broken stubs are one skin.
    p, f, uv, slots, joints = union(src.frame, mesh_for, attr, object_for, c, field, draft, macro)
    tree.stats.update(
        framework_vertices=len(p),
        framework_triangles=len(f),
        total_triangles=len(f) + len(tree.triangles),
        variation=variation,
    )
    print("GEOMETRY", tree.stats, flush=True)
    wood = mesh_for(kind + "  /  bole and primary limbs", p, f, uv)
    for name, value in zip(("collar", "wood_rest", "wood_planes", "copper"), joints):
        attr(wood, name, value)
    del p, f, uv, field, joints
    old = unite(bark_shader(kind, maps), kind)
    bough = shoot_shader(kind, False)
    young = shoot_shader(kind, True)
    broken = cut_surface(kind)
    for mat in [old, broken]:
        wood.materials.append(mat)
    wood.polygons.foreach_set("material_index", slots)
    del slots

    def part(title, mesh, parent=None):
        mesh.update()
        obj = object_for(c, tag + "   /   " + title, mesh)
        obj["species"] = kind
        obj["part"] = title
        obj["growth_seed"] = int(seed)
        grow_shape(obj, growth, seed, variation)
        attach(obj, wind, kind)
        if parent is None:
            obj.location = (x, y, 0)
        else:
            follow(obj, parent)
        return obj

    trunk = part("Framework", wood)
    n = tree.wood_points
    nf = tree.wood_faces
    rods = mesh_for(kind + "   /   twigs and laterals", tree.vertices[:n], tree.triangles[:nf], tree.uv[:nf])
    rods.materials.append(bough)
    rods.materials.append(young)
    rods.polygons.foreach_set("material_index", tree.wood_slots)
    attr(rods, "pendant", tree.pendant[:n])
    stems = part("Branches", rods, trunk)
    lamina = mesh_for(
        kind + "   /   individual leaves", tree.vertices[n:], tree.triangles[nf:] - n, tree.uv[nf:]
    )
    lamina.materials.append(leaves(kind, not draft))
    attr(lamina, "blade_rest", tree.offset[n:])
    attr(lamina, "blade_axis", tree.axis[n:])
    attr(lamina, "pendant", tree.pendant[n:])
    canopy = part("Foliage", lamina, trunk)
    canopy["leaves"] = int(tree.stats["leaves"])
    canopy["tips"] = (tree.tips[:: max(1, len(tree.tips) // 1800)] - n).tolist()
    tree.anchors[:, 1] -= n
    stems["anchor_pairs"] = tree.anchors.astype("i").ravel().tolist()
    tip = tree.vertices[tree.tips]
    score = tip[:, 1] + 0.31 * np.abs(tip[:, 0]) + 0.27 * np.abs(tip[:, 2] - 3.8)
    return trunk, tree.stats, (canopy, int(tree.tips[score.argmin()] - n))


def camera(c, name, eye, at, lens=55.0, fstop=None):
    data = bpy.data.cameras.new(name)
    data.lens = lens
    data.clip_start = 0.01
    data.clip_end = 240.0
    obj = object_for(c, name, data)
    obj.location = eye
    delta = Vector(at) - Vector(eye)
    obj.rotation_euler = delta.to_track_quat("-Z", "Y").to_euler()
    if fstop:
        data.dof.use_dof = True
        data.dof.focus_distance = delta.length
        data.dof.aperture_fstop = fstop
        data.dof.aperture_blades = 9
    return obj


def prepare(scene):
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 64
    scene.cycles.preview_samples = 8
    scene.cycles.use_denoising = True
    scene.cycles.denoising_input_passes = "RGB_ALBEDO_NORMAL"
    scene.cycles.max_bounces = 6
    scene.cycles.diffuse_bounces = 3
    scene.cycles.glossy_bounces = 3
    scene.cycles.transmission_bounces = 5
    scene.cycles.use_adaptive_sampling = True
    scene.cycles.adaptive_threshold = 0.014
    scene.cycles.seed = 17
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode = "RGB"
    scene.render.resolution_x = 1920
    scene.render.resolution_y = 1080
    scene.render.resolution_percentage = 100
    scene.render.fps = 24
    scene.frame_start = 1
    scene.frame_end = 144
    scene.sync_mode = "FRAME_DROP"
    scene.view_settings.view_transform = "AgX"
    scene.view_settings.look = "AgX - Medium High Contrast"
    scene.view_settings.exposure = 0.44
    scene.render.film_transparent = False
    scene.render.use_motion_blur = False
    scene.world = bpy.data.worlds.new("Pale afternoon sky")
    if not scene.world.node_tree:
        scene.world.use_nodes = True
    sky = scene.world.node_tree.nodes.get("Background")
    sky.inputs[0].default_value = (0.693, 0.838, 1.0, 1.0)
    sky.inputs[1].default_value = 0.65


def finish_views(views):
    """Technical macro views show the entire surface, including grooves at the silhouette."""
    for obj in views.objects:
        idx = int(obj.name[:2])
        if idx in (10, 11, 13, 14, 15, 16, 17):
            obj.data.dof.use_dof = False


def build(args):
    t = time.perf_counter()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.context.preferences.filepaths.save_version = 0
    bpy.context.preferences.filepaths.file_preview_type = "NONE"
    scene = bpy.context.scene
    scene.name = "The clearing"
    prepare(scene)
    growth = growth_graph()
    wind = wind_graph()
    trees = collection(scene.collection, "01    SPECIMENS")
    setting = collection(scene.collection, "02    CLEARING")
    views = collection(scene.collection, "03    CAMERAS")
    stats = []
    target = {}
    first = None
    species = {args.specimen} if args.specimen else {"Oak", "Pine"}
    plots = [(j, a) for j, a in enumerate(PLOTS) if a[0] in species]
    for j, (kind, x, y) in plots:
        seed = getattr(args, kind.lower() + "_seed")
        if seed is None:
            seed = (args.seed + 31 * j) % 1000000
        obj, row, anchor = grow(trees, growth, wind, kind, x, y, seed, args.draft, args.variation, args.macro)
        if not first:
            first = obj
        target[kind] = anchor
        stats.append(row)
    planting = collection(setting, "Meadow")
    lawn = plant(
        planting,
        mesh_for,
        object_for,
        attr,
        args.grass_seed,
        args.draft,
        plots[0][1][1] if args.specimen else None,
    )
    stats.append({"kind": "Meadow", "seed": args.grass_seed, "geometry": lawn})
    scene.frame_set(1)
    graph = bpy.context.evaluated_depsgraph_get()
    sun = bpy.data.lights.new("Afternoon", "SUN")
    sun.energy = 6.6
    sun.color = (1.0, 0.854, 0.652)
    sun.angle = 0.06
    light = object_for(setting, "Afternoon sun", sun)
    light.location = (-9.0, -5.0, 17.0)
    light.rotation_euler = Vector((0.85, 0.38, -0.79)).to_track_quat("-Z", "Y").to_euler()
    if args.field_light:
        outdoor(scene)
    else:
        analytic(scene)
    if not args.no_woodlot:
        stats.append(
            dict(
                kind="Copse",
                **woodlot(
                    collection(setting, "Distant woodland"), mesh_for, object_for, args.seed, args.draft
                ),
            )
        )
    scene.camera = camera(views, "01   Clearing", (-3.962, -34.525, 3.37), (-4.97, 0.38, 6.03), 46.0, 2.8)
    for j, (kind, x, y) in plots:
        camera(
            views,
            "0%d   " % (j + 2) + kind,
            (x - 3.55, y - 19.6, 4.38),
            (x, y, 4.88 if kind == "Oak" else 6.27 if kind == "Pine" else 3.89),
            (34.8 if kind == "Oak" else 28.0 if kind == "Pine" else 43.0),
            3.5,
        )
        canopy, idx = target[kind]
        at = np.asarray(canopy.evaluated_get(graph).data.vertices[idx].co) + np.array([x, y, 0.0])
        camera(
            views,
            "0%d   " % (j + 5) + kind + "  •  foliage",
            at + np.array([-0.54, -1.37, 0.39]),
            at,
            81.0,
            6.3,
        )
    camera(views, "08   Oak  •  trunk", (-10.0, -3.7, 1.18), (-8.74, 0.45, 1.27), 59.0, 7.1)
    camera(views, "09   Oak  •  forks", (-10.42, -3.92, 1.32), (-8.45, 0.51, 3.03), 47.0, 7.1)
    camera(views, "10   Pine  •  bark", (-1.29, -0.29, 1.35), (0.05, 1.06, 1.13), 62.0, 8.9)
    if "Willow" in species:
        camera(views, "11   Willow  •  bark", (9.1772, -0.579, 1.194), (8.42, 0.059, 1.085), 29.0, 18.0)
    camera(views, "12   Fescue", (4.13, -2.41, 0.485), (4.73, -1.26, 0.19), 75.0, 14.5)
    camera(views, "13   Oak  •  bark", (-9.52, -0.94, 1.37), (-8.72, 0.51, 1.32), 83.0, 9.8)
    camera(views, "14   Oak  •  branch union", (-7.59, -2.44, 1.44), (-8.4, 0.30, 2.27), 53.0, 12.0)
    camera(views, "15   Pine  •  lateral shoot", (-1.68, -1.65, 2.75), (0.06, 0.99, 3.86), 45.0, 18.0)
    if "Willow" in species:
        camera(views, "16   Willow  •  fork", (7.760524, -0.474202, 1.815490), (8.37, 0.03, 2.298), 20.0)
    camera(views, "17   Oak  •  lateral wood", (-6.64, -1.95, 2.24), (-7.10, 0.16, 3.30), 58.0, 15.0)
    camera(views, "18   Clearing  •  side view", (5.26, -32.2, 3.1), (-4.97, 0.38, 6.03), 46.0, 2.8)
    if args.specimen:
        scene.camera = next(o for o in views.objects if o.name.startswith("0" + str(plots[0][0] + 2)))
        for obj in list(views.objects):
            if args.specimen not in obj.name:
                bpy.data.objects.remove(obj, do_unlink=True)
    finish_views(views)
    bpy.context.view_layer.objects.active = first
    first.select_set(True)
    scene.frame_set(1)
    for screen in bpy.data.screens:
        for area in screen.areas:
            if area.type == "VIEW_3D":
                space = area.spaces.active
                space.overlay.show_overlays = False
                space.region_3d.view_perspective = "CAMERA"
                space.region_3d.view_camera_zoom = 7
                space.shading.color_type = "MATERIAL"
                space.shading.show_cavity = True
    path = Path(args.output).resolve()
    path.parent.mkdir(exist_ok=True, parents=True)
    path.with_suffix(".json").write_text(json.dumps(stats, indent=2), encoding="utf8")
    bpy.ops.wm.save_as_mainfile(filepath=str(path), compress=True)
    print("CREATED", path, "seconds", round(time.perf_counter() - t, 2), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    quality = parser.add_mutually_exclusive_group()
    quality.add_argument("--draft", action="store_true")
    quality.add_argument("--macro", action="store_true")
    parser.add_argument("--specimen", choices=["Oak", "Pine", "Willow"])

    def integer_seed(value):
        seed = int(value)
        if seed < 0 or seed > 999999:
            raise argparse.ArgumentTypeError("Seed must be in 0..999999")
        return seed

    parser.add_argument("--seed", type=integer_seed, default=741)
    for kind, _, _ in PLOTS:
        parser.add_argument("--" + kind.lower() + "-seed", type=integer_seed)
    parser.add_argument("--grass-seed", type=integer_seed, default=1287)
    parser.add_argument("--no-woodlot", action="store_true")
    parser.add_argument(
        "--field-light", action="store_true", help="Use a photographic world in place of the procedural sky"
    )
    parser.add_argument("--variation", type=float, default=0.74)
    parser.add_argument("--output", default="Clearing.blend")
    if not bpy.app.background or bpy.data.filepath:
        raise RuntimeError("Use --factory-startup -b without an open .blend file")
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :])
    if not 0 <= args.variation <= 1.6:
        parser.error("Variation must be in 0..1.6")
    build(args)
