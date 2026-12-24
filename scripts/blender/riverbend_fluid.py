"""Create a separate Tileink Fluid edition of the original Riverbend project.

blender -b Riverbend.blend --python-exit-code 1 -P riverbend_fluid.py -- output.blend
"""
from pathlib import Path
import sys

import bpy


def setup(scene, mode="SWE_PBF"):
    river = next(o for o in scene.objects if o.name == "River   /   Moving water")
    # Only remove legacy simulation inputs from the derived scene. Keep
    # the rest surface, point data, bed, rocks, vegetation and river cameras.
    for modifier in list(river.modifiers):
        if modifier.name.startswith("Flow"):
            river.modifiers.remove(modifier)
    for obj in list(scene.objects):
        if obj.name in ("Hanging spray   /   FLIP", "FLIP    /    Water surface and aeration"):
            bpy.data.objects.remove(obj, do_unlink=True)
    river.tileink_fluid.mode = mode
    river.tileink_fluid.cell = .40 if mode == "FLIP_APIC" else .65
    river.update_tag()
    scene.camera = next(o for o in scene.objects if o.type == "CAMERA" and o.name.startswith("04 "))
    scene.render.engine = "TILEINK"
    scene.render.resolution_percentage = 100
    scene.render.resolution_x = 1920
    scene.render.resolution_y = 1080
    scene.tileink.mode = "Path"
    scene.tileink.samples = 1
    scene.tileink.bounces = 6
    scene.tileink.filter = "RR_RTXPT_F"
    scene.tileink.path_roulette = True
    scene.tileink.roulette_threshold = .25
    scene.tileink.cache = "Off"
    scene.tileink.restir_pt = False
    scene.tileink.lod_mode = "Original"
    # The authoring world's procedural sky has no equivalent in the bridge.
    scene.world = bpy.data.worlds.new("River daylight")
    if not scene.world.node_tree:
        scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    bg.inputs["Color"].default_value = (.3318, .4424, .632, 1.)
    bg.inputs["Strength"].default_value = 1.
    bpy.context.view_layer.objects.active = river
    bpy.context.view_layer.update()
    return river


if __name__ == "__main__":
    args = sys.argv[sys.argv.index("--")+1:]
    output = Path(args[0]).resolve()
    if output.exists() or output.suffix.lower() != ".blend":
        raise ValueError("Choose a new .blend path, distinct from the source")
    script = Path(__file__).resolve().parent
    sys.path[:0] = [str(script), str(script.parents[1]/"plugins")]
    if not hasattr(bpy.types.Scene, "tileink"):
        import tileink
        tileink.register()
    if not hasattr(bpy.types.Object, "tileink_fluid"):
        import fluid
        fluid.register()
    setup(bpy.context.scene, args[1] if len(args) > 1 else "SWE_PBF")
    bpy.ops.wm.save_as_mainfile(filepath=str(output), relative_remap=True, copy=True, compress=True)
