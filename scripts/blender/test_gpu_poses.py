"""A trusted caller supplies two HLSL kernels. Run with a factory Blender scene."""
from pathlib import Path
import sys

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink

SHIFT = """
Texture2D<float4> source : register(t0);
cbuffer controls : register(b1) { float4 offset; };
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> shifted : register(u2);
[numthreads(64, 1, 1)]
void translate(uint2 p : SV_DispatchThreadID) {
    float4 v = source.Load(int3(p,0));
    shifted[p] = v + offset * v.w;
}
"""
STORE = """
Texture2D<float4> shifted : register(t0);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> dest : register(u1);
[numthreads(64, 1, 1)]
void store_pose(uint2 p : SV_DispatchThreadID) {
    dest[p] = shifted.Load(int3(p,0));
}
"""


def build(program, mesh):
    # Preserve split normals at hard cube edges, even across material packets.
    for out in program.outputs:
        data = np.zeros((out.rows, 512, 4), "<f4")
        v = data.reshape(-1, 2, 4)[:len(out.points)]
        v[:, 0, :3] = [mesh.vertices[i].co for i in out.points]
        v[:, 0, 3] = 1
        v[:, 1, :3] = [mesh.corner_normals[i].vector for i in out.corners]
        base = program.table(data)
        temp = program.scratch(512, out.rows)
        groups = (8, out.rows, 1)
        program.dispatch(SHIFT, "translate", (64, 1, 1), groups,
                         [("source", base), ("controls", program.uniform)], ("shifted", temp))
        program.dispatch(STORE, "store_pose", (64, 1, 1), groups, [("shifted", temp)], ("dest", out.target))


def export(cache):
    bpy.context.view_layer.update()
    graph = bpy.context.evaluated_depsgraph_get()
    cache.invalidate(graph)
    size = [96, 64]
    request = cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)
    request.update(samples=1, bounces=1, filter="Off", cache="Off", cluster_diagnostics=True)
    return request


def test_worker(api):
    worker = tileink.Worker(api)
    cache = tileink.SceneCache(worker.root)
    scene = bpy.context.scene
    cube = bpy.data.objects["Cube"]
    version = 0
    delta = 0.
    scale = None

    def provider(obj, graph):
        if obj.original == cube:
            return tileink.GpuPose(version, (delta, 0, 0, 0), ((delta - 1, -1, -1), (delta + 1, 1, 1)),
                                   build, lod_scale=scale)
        return None

    def render(request, visible):
        worker.start(request)
        frame, info = worker.receive()
        assert np.isfinite(frame).all()
        value = frame[29:35, 45:51, 0].mean()
        assert bool(value > 1.) == visible, (api, value, visible)
        return info

    try:
        tileink.register_pose_provider(provider)
        try:
            for mode in ("Path", "Hybrid"):
                scene.tileink.mode = mode
                delta = 0.
                first = export(cache)
                assert first["reset"]
                program, = first["gpu_poses"]
                assert len(program["streams"]) == 2
                initial = render(first, True)
                assert initial["gpu_pose_programs"] == 1
                old = {p.name: p.stat().st_mtime_ns for p in cache.root.iterdir()
                       if p.suffix in (".bin", ".idx", ".table", ".pose")}
                delta = 12.
                second = export(cache)
                assert not second["reset"]
                assert second["gpu_poses"][0]["program"] == program["program"]
                assert old == {p.name: p.stat().st_mtime_ns for p in cache.root.iterdir()
                               if p.suffix in (".bin", ".idx", ".table", ".pose")}
                info = render(second, False)
                assert info["uploaded"] == 0 and info["mesh_refits"] == 2, info
                assert info["direct"] == initial["direct"]
                version += 1
                third = export(cache)
                assert third["reset"] and third["gpu_poses"][0]["program"] != program["program"]
                render(dict(third, single_frame=True), False)
            scene.tileink.lod_mode = "Continuous"
            # Unknown deformations and emitters must retain original topology.
            assert render(export(cache), False)["lod_instances"] == 0
            scale = 0.5
            try:
                export(cache)
                raise AssertionError("Accepted invalid pose error scale")
            except ValueError as error:
                assert "lod_scale" in str(error)
            scale = 1.
            assert render(export(cache), False)["lod_instances"] == 0
            # A rigidly translated grid has a known deformation scale.
            # Moving the camera is not necessary to test the zero-error cut.
            original = cube.data
            grid = bpy.data.meshes.new("GPU pose grid")
            n = 16
            grid.from_pydata([(2*x/n - 1, 2*y/n - 1, 0.) for y in range(n+1) for x in range(n+1)], [],
                             [(i, i+1, i+n+2, i+n+1) for y in range(n) for x in range(n)
                              for i in (y*(n+1)+x,)])
            grid.polygons.foreach_set("use_smooth", np.ones(len(grid.polygons), dtype=np.bool_))
            grid.update()
            try:
                cube.data = grid
                version += 1
                delta = 0.
                scene.tileink.mode = "Path"
                request = export(cache)
                assert request["gpu_poses"][0]["lod_scale"] == 1.
                worker.start(request)
                image, info = worker.receive()
                assert np.isfinite(image).all()
                assert info["lod_instances"] > 0 and info["triangles"] < 2*n*n, info
                scene.tileink.lod_mode = "Original"
                worker.start(export(cache))
                image, info = worker.receive()
                assert np.isfinite(image).all()
                assert info["lod_instances"] == 0 and info["triangles"] == 2*n*n, info
            finally:
                cube.data = original
                bpy.data.meshes.remove(grid)
                scene.tileink.lod_mode = "Original"
        finally:
            tileink.unregister_pose_provider(provider)
        plain = export(cache)
        assert plain["reset"] and "gpu_poses" not in plain
        assert not list(cache.root.glob("*.table")) and not list(cache.root.glob("*.pose"))
        assert render(plain, True)["gpu_pose_programs"] == 0
        print("PASS", api, "GPU pose registration, scratch, split materials, refit, LOD, rebind and unload")
    finally:
        worker.close()


if __name__ == "__main__":
    tileink.register()
    try:
        bpy.context.scene.render.engine = "TILEINK"
        mesh = bpy.data.objects["Cube"].data
        mesh.materials.clear()
        for name in ("A", "B"):
            material = bpy.data.materials.new(name)
            if material.node_tree is None:
                material.use_nodes = True
            inputs = material.node_tree.nodes.get("Principled BSDF").inputs
            inputs["Emission Color"].default_value = (1., .2, 0., 1.)
            inputs["Emission Strength"].default_value = 4.
            mesh.materials.append(material)
        for poly in mesh.polygons:
            poly.material_index = poly.index % 2
        apis = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
        for api in apis or ("dx12", "vulkan"):
            test_worker(api)
    finally:
        bpy.context.scene.render.engine = "CYCLES"
        tileink.unregister()
