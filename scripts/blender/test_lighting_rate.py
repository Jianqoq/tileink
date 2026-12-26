"""Check native lighting coverage. Pass -- --rr to exercise both release workers."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def request(cache):
    graph = bpy.context.evaluated_depsgraph_get()
    size = [137, 97]
    camera = tileink.camera_for(graph.scene_eval, graph, size)
    result = cache.export(graph, camera, size)
    assert result["size"] == size
    return result


def exercise(settings, api):
    settings.backend = api
    worker = tileink.Worker(api)
    try:
        cache = tileink.SceneCache(worker.root)
        for rate in (100, 75, 50, 25, 100):
            settings.trace_percent = str(rate)
            for frame in range(2):
                data = request(cache)
                assert data["trace_percent"] == rate
                # Older manifests have no explicit rate.
                if rate == 100 and frame == 0:
                    del data["trace_percent"]
                worker.start(dict(data, reset=False))
                pixels, info = worker.receive()
                assert info["trace_percent"] == rate and info["history_index"] == frame, info
                assert info["rr_preset_hint"] == "F" and not info["orca_active"], info
                assert np.isfinite(pixels).all() and np.all(pixels[..., 3] == 1)
    finally:
        worker.close()


tileink.register()
try:
    scene = bpy.context.scene
    scene.render.engine = "TILEINK"
    s = scene.tileink
    assert s.trace_percent == "100"
    s.samples, s.bounces, s.filter = 1, 6, "RR_RTXPT_F"
    with TemporaryDirectory() as folder:
        cache = tileink.SceneCache(Path(folder))
        for rate in ("100", "75", "50", "25"):
            s.trace_percent = rate
            assert request(cache)["trace_percent"] == int(rate)
        assert not s.nrc and not request(cache).get("nrc", False)
        for key, value in [("samples", 4), ("filter", "Off"), ("cache", "Orca"), ("nrc", True)]:
            old = getattr(s, key)
            setattr(s, key, value)
            exported = request(cache)
            assert exported["trace_percent"] == 100
            assert exported.get("nrc", False) == (key == "nrc")
            setattr(s, key, old)
            assert request(cache)["trace_percent"] == 25
        s.filter = "RR_RTXPT"
        assert request(cache)["trace_percent"] == 25
        s.filter = "RR_RTXPT_F"
    if "--rr" in sys.argv:
        for backend in ("dx12", "vulkan"):
            exercise(s, backend)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
