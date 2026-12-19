"""Focused Blender bridge check. Use --factory-startup --background on a CLAS device."""
from pathlib import Path
import sys

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def run(scene, backend):
    settings = scene.tileink
    settings.backend = backend
    settings.filter = "Off"
    settings.ray_geometry = "Tileink"
    settings.cluster_source = "Mesh"
    worker = tileink.Worker(backend)
    cache = tileink.SceneCache(worker.root)

    def export():
        bpy.context.view_layer.update()
        graph = bpy.context.evaluated_depsgraph_get()
        size = [320, 180]
        return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)

    def draw(request, count):
        worker.start(dict(request, single_frame=False))
        result, info = worker.receive()
        assert info["ray_clusters"] == count and info["triangles"] == 12, info
        assert info["ray_geometry"] == ("RtxMegaGeometry" if count else "Tileink"), info
        assert np.isfinite(result).all() and result[:, :, :3].max() > 0
        return result

    try:
        legacy = export()
        del legacy["ray_geometry"]
        baseline = draw(legacy, 0)
        settings.ray_geometry = "RtxMegaGeometry"
        request = export()
        token = request["objects"][0]["clusters"]
        labels = np.fromfile(worker.root / f"{token}.cls", dtype="<u4")
        assert dict(zip(*np.unique(labels, return_counts=True))) == {2: 4, 7: 4, 19: 4}
        np.testing.assert_array_equal(baseline, draw(request, 3))
        settings.cluster_source = "Fixed"
        settings.cluster_size = 5
        request = export()
        labels = np.fromfile(worker.root / f"{request['objects'][0]['clusters']}.cls", dtype="<u4")
        np.testing.assert_array_equal(labels, np.arange(12) // 5)
        np.testing.assert_array_equal(baseline, draw(request, 3))
        settings.cluster_source = "Auto"
        np.testing.assert_array_equal(baseline, draw(export(), 1))
        assert not list(worker.root.glob("*.cls"))
        settings.ray_geometry = "Tileink"
        np.testing.assert_array_equal(baseline, draw(export(), 0))
        try:
            worker.start(dict(legacy, ray_geometry="unknown"))
            worker.receive()
        except RuntimeError as exc:
            assert "geometry" in str(exc)
        else:
            raise AssertionError("unknown geometry accepted")
        print("PASS ray clusters", backend, flush=True)
    finally:
        worker.close()


tileink.register()
try:
    scene = bpy.context.scene
    assert scene.tileink.ray_geometry == "Tileink"
    scene.render.engine = "TILEINK"
    mesh = bpy.data.objects["Cube"].data
    attr = mesh.attributes.new("tileink_cluster", "INT", "FACE")
    attr.data.foreach_set("value", np.array([2, 7, 19, 2, 7, 19], "i"))
    mesh.update()
    for backend in ("dx12", "vulkan"):
        run(scene, backend)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
