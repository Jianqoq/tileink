"""Check NRC switching, unsupported requests and SDK fallback on release workers.

Set TILEINK_BLENDER_DX12 and TILEINK_BLENDER_VULKAN to the two executables.
With a supported RTXGI installation pass -- --active to require real queries.
Without the flag, use an intentionally missing library and require exact fallback.
"""
import os
from pathlib import Path
import sys

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def exercise(backend, active):
    settings = bpy.context.scene.tileink
    settings.backend = backend
    settings.samples, settings.bounces, settings.filter = 1, 6, "Off"
    settings.nrc = False
    worker = tileink.Worker(backend)
    try:
        cache = tileink.SceneCache(worker.root)
        size = [321, 181]  # Edge tiles contain fewer than 64 pixels.

        def draw(requested, **overrides):
            settings.nrc = requested
            graph = bpy.context.evaluated_depsgraph_get()
            camera = tileink.camera_for(graph.scene_eval, graph, size)
            data = cache.export(graph, camera, size)
            assert data.get("nrc", False) == requested
            worker.start(dict(data, reset=True, **overrides))
            pixels, info = worker.receive()
            assert np.isfinite(pixels).all() and (pixels[..., 3] == 1).all()
            assert pixels[..., :3].max() > 0
            assert not info["sharc_active"] and not info["orca_active"]
            return pixels.copy(), info["nrc_active"]

        reference, used = draw(False)
        assert not used
        enabled, used = draw(True)
        assert used == active
        if not active:
            np.testing.assert_array_equal(enabled, reference)
        for overrides in ({"samples": 4}, {"bounces": 1}):
            _, used = draw(True, **overrides)
            assert not used
        restored, used = draw(False)
        assert not used
        np.testing.assert_array_equal(restored, reference)
        print(backend, "NRC available", active)
    finally:
        worker.close()


active = "--active" in sys.argv
if not active:
    os.environ["TILEINK_NRC"] = str(Path(__file__).resolve().with_name("absent-nrc.dll"))
tileink.register()
try:
    bpy.context.scene.render.engine = "TILEINK"
    for api in ("dx12", "vulkan"):
        exercise(api, active)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
