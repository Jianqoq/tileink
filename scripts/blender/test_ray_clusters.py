"""Focused Blender bridge check. Use --factory-startup --background on a CLAS and PTLAS device."""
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
    settings.cluster_triangles = 128
    settings.cluster_vertices = 128
    settings.cluster_group_size = 32
    settings.node_width = 8
    settings.clas_pool_mib = 2048
    settings.geometry_pool_mib = 2048
    settings.lod_error_pixels = 1.0
    settings.lod_mode = "Original"
    worker = tileink.Worker(backend)
    cache = tileink.SceneCache(worker.root)

    def export():
        bpy.context.view_layer.update()
        graph = bpy.context.evaluated_depsgraph_get()
        size = [320, 180]
        return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)

    defaults = dict(cluster_triangles=128, cluster_vertices=128, cluster_group_size=32,
                    node_width=8, clas_pool_mib=2048, geometry_pool_mib=2048)

    def draw(request, count, uploaded=None):
        worker.start(dict(request, single_frame=False))
        result, info = worker.receive()
        expected_error = request.get("lod_error_pixels", 0) if request.get("lod_mode") == "Continuous" else 0
        assert info["lod_error_pixels"] == expected_error, info
        for k, v in defaults.items():
            assert info["mega_geometry"][k] == request.get(k, v), (k, info)
        if count:
            assert info["mega_geometry_usage"]["geometry_bytes"] > 0, info
            assert info["mega_geometry_usage"]["clas_bytes"] > 0, info
        if uploaded is not None:
            assert info["uploaded"] == uploaded, info
        assert info["lod_instances"] == 0 and info["lod_resident_bytes"] == 0, info
        assert info["tlas_mode"] == request.get("tlas_mode", "Standard"), info
        assert info["partitions"] == int(info["tlas_mode"] == "Partitioned"), info
        assert info["ray_clusters"] == count and info["triangles"] == 12, info
        assert info["ray_geometry"] == ("RtxMegaGeometry" if count else "Tileink"), info
        assert np.isfinite(result).all() and result[:, :, :3].max() > 0
        return result

    try:
        legacy = export()
        assert legacy["lod_mode"] == "Original" and legacy["lod_error_pixels"] == 0
        for key in ("ray_geometry", "tlas_mode", "lod_mode", "lod_error_pixels", "lod_cache_mib", *defaults):
            del legacy[key]
        baseline = draw(legacy, 0)
        settings.ray_geometry = "RtxMegaGeometry"
        request = export()
        token = request["objects"][0]["clusters"]
        labels = np.fromfile(worker.root / f"{token}.cls", dtype="<u4")
        assert dict(zip(*np.unique(labels, return_counts=True))) == {2: 4, 7: 4, 19: 4}
        np.testing.assert_array_equal(baseline, draw(request, 3))
        # Explicit no-LOD must ignore a stale nonzero slider. Face labels
        # also pin original connectivity when a nonzero error is requested.
        np.testing.assert_array_equal(baseline, draw(dict(request, lod_error_pixels=20), 3))
        settings.lod_mode = "Continuous"
        settings.lod_error_pixels = 0.25
        settings.lod_cache_mib = 0
        continuous = export()
        assert continuous["lod_error_pixels"] == 0.25 and continuous["lod_cache_mib"] == 0
        np.testing.assert_array_equal(baseline, draw(continuous, 3))
        settings.lod_error_pixels = 0
        np.testing.assert_array_equal(baseline, draw(export(), 3))
        settings.lod_mode = "Original"
        settings.lod_error_pixels = 0.25
        settings.cluster_source = "Fixed"
        settings.cluster_size = 5
        request = export()
        labels = np.fromfile(worker.root / f"{request['objects'][0]['clusters']}.cls", dtype="<u4")
        np.testing.assert_array_equal(labels, np.arange(12) // 5)
        np.testing.assert_array_equal(baseline, draw(request, 3))
        settings.cluster_source = "Auto"
        settings.cluster_triangles = 128
        np.testing.assert_array_equal(baseline, draw(export(), 1))
        settings.cluster_triangles = 1
        settings.cluster_vertices = 3
        settings.cluster_group_size = 4
        settings.node_width = 2
        settings.clas_pool_mib = 3
        settings.geometry_pool_mib = 7
        custom = export()
        assert [custom[k] for k in defaults] == [1, 3, 4, 2, 3, 7]
        np.testing.assert_array_equal(baseline, draw(custom, 12, 1))
        settings.clas_pool_mib = 0
        settings.geometry_pool_mib = 0
        resized = export()
        assert not resized["reset"]
        # Changing only the pools must preserve history. Compare the same
        # second sample with and without the resize, not a fresh first sample.
        continued = draw(resized, 12, 0)
        np.testing.assert_array_equal(baseline, draw(dict(custom, reset=True), 12, 0))
        np.testing.assert_array_equal(continued, draw(dict(custom, reset=False), 12, 0))
        settings.cluster_triangles = 128
        settings.cluster_vertices = 128
        settings.lod_mode = "Continuous"
        settings.lod_error_pixels = 1
        np.testing.assert_array_equal(baseline, draw(export(), 1, 1))
        settings.node_width = 8
        np.testing.assert_array_equal(baseline, draw(export(), 1, 1))
        for key, value in defaults.items():
            setattr(settings, key, value)
        settings.lod_mode = "Original"
        assert not list(worker.root.glob("*.cls"))
        settings.tlas_mode = "Partitioned"
        assert export()["tlas_mode"] == "Partitioned"
        np.testing.assert_array_equal(baseline, draw(export(), 1))
        settings.ray_geometry = "Tileink"
        np.testing.assert_array_equal(baseline, draw(export(), 0))
        settings.tlas_mode = "Standard"
        np.testing.assert_array_equal(baseline, draw(export(), 0))
        for patch, message in ((dict(ray_geometry="unknown"), "geometry"),
                               (dict(tlas_mode="unknown"), "TLAS"),
                               (dict(lod_mode="unknown"), "LOD"),
                               (dict(lod_mode="Continuous", lod_error_pixels=-1), "LOD"),
                               (dict(cluster_triangles=257), "cluster_triangles"),
                               (dict(cluster_vertices=2), "cluster_vertices"),
                               (dict(cluster_group_size=0), "cluster_group_size"),
                               (dict(node_width=1), "node_width"),
                               (dict(clas_pool_mib=65537), "clas_pool_mib"),
                               (dict(geometry_pool_mib=65537), "geometry_pool_mib")):
            try:
                worker.start(dict(legacy, **patch))
                worker.receive()
            except RuntimeError as exc:
                assert message in str(exc), exc
            else:
                raise AssertionError(f"invalid settings accepted {patch}")
        # An evaluated mesh with a pose used to lose its Fixed source
        # when the exporter looked up the shape key's session ID.
        cube = bpy.data.objects["Cube"]
        cube.shape_key_add(name="Basis")
        try:
            cache.geometry.clear()
            settings.ray_geometry = "RtxMegaGeometry"
            settings.cluster_source = "Fixed"
            settings.cluster_triangles = 5
            settings.cluster_vertices = 6
            request = export()
            obj = request["objects"][0]
            assert obj["pose"] and obj["clusters"], obj
            labels = np.fromfile(worker.root / f"{obj['clusters']}.cls", dtype="<u4")
            np.testing.assert_array_equal(labels, np.arange(12) // 2)
            draw(request, 6)
        finally:
            cube.shape_key_clear()
        print("PASS ray clusters", backend, flush=True)
    finally:
        worker.close()


tileink.register()
try:
    scene = bpy.context.scene
    assert scene.tileink.tlas_mode == "Standard"
    assert scene.tileink.ray_geometry == "Tileink" and scene.tileink.lod_mode == "Original"
    assert (scene.tileink.lod_error_pixels, scene.tileink.cluster_triangles, scene.tileink.cluster_vertices,
            scene.tileink.cluster_group_size, scene.tileink.node_width, scene.tileink.clas_pool_mib,
            scene.tileink.geometry_pool_mib) == (1.0, 128, 128, 32, 8, 2048, 2048)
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
