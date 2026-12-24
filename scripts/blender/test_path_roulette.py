"""Check the optional suffix setting with the two release workers. Pass -- --rr for RR F."""
from pathlib import Path
import sys

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def exercise(backend):
    settings = bpy.context.scene.tileink
    settings.backend = backend
    settings.mode = "Path"
    settings.samples = 1
    settings.filter = "Off"
    settings.cache = "Off"
    settings.bounces = 6
    size = [129, 97]
    worker = tileink.Worker(backend)
    cache = tileink.SceneCache(worker.root)

    def export():
        graph = bpy.context.evaluated_depsgraph_get()
        return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)

    def draw(request, active, **changes):
        worker.start(dict(request, **changes))
        pixels, info = worker.receive()
        assert info["path_roulette"] is active, info
        threshold = changes.get("roulette_threshold", request.get("roulette_threshold", 0.25))
        assert info["roulette_threshold"] == (threshold if active else None), info
        assert np.isfinite(pixels).all() and (pixels[:, :, 3] == 1).all()
        return pixels, info

    try:
        settings.path_roulette = False
        legacy = export()
        assert legacy.pop("path_roulette") is False
        assert legacy.pop("roulette_threshold") == 0.25
        reference, _ = draw(legacy, False, reset=True)
        settings.path_roulette = True
        enabled = export()
        assert enabled["path_roulette"] is True
        draw(legacy, True, path_roulette=True, reset=True)
        settings.roulette_threshold = 0.03125
        enabled = export()
        assert enabled["roulette_threshold"] == 0.03125
        draw(enabled, True, reset=True)
        settings.roulette_threshold = 0.25
        settings.bounces = 1
        assert export()["path_roulette"] is False
        draw(enabled, False, bounces=1)
        settings.bounces = 6
        settings.cache = "Orca"
        settings.orca_seed_percent = 6.25
        cached = export()
        assert cached["path_roulette"] is True
        _, info = draw(cached, True, reset=True)
        assert info["orca_active"] and info["orca_seed_pixels"] == round(np.prod(size) / 16)
        settings.orca_seed_percent = 100.
        bypass = export()
        assert bypass["path_roulette"] is True
        filtered, info = draw(bypass, True, reset=True)
        assert not info["orca_active"]
        uncached, _ = draw(bypass, True, cache="Off", reset=True)
        assert np.array_equal(filtered, uncached)
        settings.cache = "Off"
        settings.path_roulette = False
        disabled = export()
        restored, _ = draw(disabled, False, reset=True)
        assert np.array_equal(reference, restored)
        if "--rr" in sys.argv:
            for active, threshold, history in [
                (False, 0.25, 0), (False, 0.03125, 1),
                (True, 0.25, 0), (True, 0.25, 1),
                (True, 0.03125, 0), (True, 0.03125, 1), (False, 0.25, 0),
            ]:
                _, info = draw(disabled, active, filter="RR_RTXPT_F", path_roulette=active,
                               roulette_threshold=threshold, reset=False)
                assert info["history_index"] == history, info
                assert info["rr_preset_hint"] == "F"
    finally:
        worker.close()
    print("PASS path roulette", backend, flush=True)


tileink.register()
try:
    scene = bpy.context.scene
    scene.render.engine = "TILEINK"
    assert not scene.tileink.path_roulette
    bpy.ops.mesh.primitive_plane_add(size=20, location=(0, 0, -1.001))
    for api in ("dx12", "vulkan"):
        exercise(api)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
