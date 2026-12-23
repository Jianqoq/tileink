"""Run with Blender --background --factory-startup --python-exit-code 1."""
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import bpy
import numpy as np

root = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(root / "scripts/blender"), str(root / "plugins")]
import tileink
import fluid


def check_optics():
    with TemporaryDirectory() as folder:
        cache = tileink.SceneCache(Path(folder))
        obj = bpy.data.objects["Cube"]
        mat = bpy.data.materials.new("Liquid")
        if not mat.node_tree:
            mat.use_nodes = True
        nodes = mat.node_tree.nodes
        connect = mat.node_tree.links.new
        output = nodes.get("Material Output")
        bsdf = nodes.get("Principled BSDF")
        bsdf.inputs["Transmission Weight"].default_value = .37
        bsdf.inputs["Alpha"].default_value = .63
        absorption = nodes.new("ShaderNodeVolumeAbsorption")
        absorption.inputs["Color"].default_value = (.25, .5, 1., 1.)
        absorption.inputs["Density"].default_value = 2.
        connect(absorption.outputs[0], output.inputs["Volume"])
        props, opts = cache.material(obj, mat, [])
        np.testing.assert_allclose([props["transmission"], props["alpha"], props["distance"]], [.37,.63,.5])
        np.testing.assert_allclose(-np.log(props["attenuation"])/props["distance"], [1.5,1.,0.])
        assert opts["alpha_blend"]
        glass = nodes.new("ShaderNodeBsdfGlass")
        glass.inputs["IOR"].default_value = 1.333
        connect(glass.outputs[0],output.inputs["Surface"])
        props, _ = cache.material(obj,mat,[])
        assert props["transmission"] == 1. and abs(props["ior"]-1.333)<1e-6
        mix = nodes.new("ShaderNodeMixShader")
        connect(glass.outputs[0],mix.inputs[1])
        bsdf.inputs["Transmission Weight"].default_value = 0
        bsdf.inputs["Alpha"].default_value = 1
        connect(bsdf.outputs[0],mix.inputs[2])
        mix.inputs[0].default_value = .3
        connect(mix.outputs[0],output.inputs["Surface"])
        props, _ = cache.material(obj,mat,[])
        np.testing.assert_allclose(props["transmission"],.7)
        image = bpy.data.images.new("Maps", width=1, height=1, alpha=True, float_buffer=True)
        image.pixels[:] = (.25,.25,.25,.75)
        tex = nodes.new("ShaderNodeTexImage")
        tex.image = image
        normal = nodes.new("ShaderNodeNormalMap")
        normal.inputs["Strength"].default_value = .4
        connect(tex.outputs["Color"],normal.inputs["Color"])
        connect(normal.outputs["Normal"],bsdf.inputs["Normal"])
        connect(tex.outputs["Color"],bsdf.inputs["Roughness"])
        connect(tex.outputs["Alpha"],bsdf.inputs["Transmission Weight"])
        connect(bsdf.outputs[0],output.inputs["Surface"])
        images = []
        props, _ = cache.material(obj,mat,images)
        assert props["data_maps"] == [0,1,2] and props["glass"]
        np.testing.assert_allclose(props["normal_scale"],.4)
        for entry, expected in zip(images, ([255,64,255,255], [191,255,255,255], [64,64,64,191])):
            np.testing.assert_array_equal(np.fromfile(Path(folder)/f"{entry['id']}.rgba", "u1"), expected)


def check_solver(api, obj, mode):
    scene = bpy.context.scene
    obj.tileink_fluid.mode = mode
    obj.tileink_fluid.cell = .21
    obj.tileink_fluid.speed_x = .8
    worker = tileink.Worker(api)
    try:
        cache = tileink.SceneCache(worker.root)
        first = None
        for step in (1,2,2,3,1):
            scene.frame_set(step)
            graph = bpy.context.evaluated_depsgraph_get()
            size = [128,72]
            request = cache.export(graph, tileink.camera_for(graph.scene_eval,graph,size), size)
            request.update(samples=1,bounces=3,filter="Off",cache="Off",reset=True,
                           cluster_diagnostics=True)
            job, = request["gpu_poses"]
            surface, = (o for o in request["objects"] if "gpu_material" in o)
            assert surface["material"]["open_interface"] and surface["material"]["thickness"] > 0
            assert job["step"] == step
            worker.start(request, reuse_unchanged=True)
            frame, record = worker.receive()
            assert np.isfinite(frame).all() and record["gpu_pose_programs"] == 1
            # A rewind rebuilds the producer's material pages. The old scene
            # must not keep sampling the textures of the discarded timeline.
            assert record["resident_scene"] == (step != 1), (step, record)
            if first is None:
                first = frame
                program = job["program"]
                desc = json.loads((worker.root/f"{program}.pose").read_text())
                assert len(desc["feedback"]) == 3 and len(desc["maps"]) == 1
                tables = {f: f.stat().st_mtime_ns for f in worker.root.glob("*.table")}
            else:
                assert job["program"] == program and record["uploaded"] == 0
                assert tables == {f: f.stat().st_mtime_ns for f in worker.root.glob("*.table")}
                if step==1:
                    np.testing.assert_array_equal(frame, first)
                if step==2:
                    assert np.max(abs(first-frame)) > 1.e-4
                    if previous == 2:
                        np.testing.assert_array_equal(frame, last)
            last, previous = frame, step
        for patch, reuse in ((dict(bounces=2), False), (dict(bounces=2), True),
                             (dict(bounces=2, size=[127, 72]), False)):
            worker.start(dict(request, **patch), reuse_unchanged=True)
            pixels, record = worker.receive()
            assert record["resident_scene"] == reuse and np.isfinite(pixels).all()
            assert pixels.shape == (72, patch.get("size", size)[0], 4)
        print("PASS", api, mode, "resident tables, repeated step, rewind, motion")
        return last
    finally:
        worker.close()


def main():
    check_optics()
    scene = bpy.context.scene
    scene.render.engine = "TILEINK"
    scene.tileink.mode = "Path"
    bpy.data.objects["Cube"].hide_set(True)
    bpy.ops.mesh.primitive_grid_add(x_subdivisions=5,y_subdivisions=5,size=5)
    obj = bpy.context.object
    mesh = obj.data
    mesh.calc_loop_triangles()
    *_, water = fluid.grid(mesh,fluid.Settings(cell=.21))
    assert np.all(water[1:-1,1:-1,0]>0), "Sparse mesh disconnected the channel"
    # Dense surface for visible deformations.
    obj.hide_set(True)
    bpy.ops.mesh.primitive_grid_add(x_subdivisions=33,y_subdivisions=33,size=5)
    obj = bpy.context.object
    for api in ("dx12","vulkan"):
        realtime = check_solver(api,obj,"SWE_PBF")
        film = check_solver(api,obj,"FLIP_APIC")
        assert np.max(abs(realtime-film)) > 1.e-5
    assert not obj.material_slots


tileink.register()
fluid.register()
try:
    main()
finally:
    bpy.context.scene.render.engine = "CYCLES"
    fluid.unregister()
    tileink.unregister()
