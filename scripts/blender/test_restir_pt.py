"""Run in Blender with the release workers. Add -- --rr to exercise RR F."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def check(backend):
    settings = bpy.context.scene.tileink
    settings.backend, settings.mode, settings.filter = backend, "Path", "Off"
    settings.bounces, settings.samples, settings.cache = 2, 1, "Off"
    settings.path_roulette = True
    settings.restir_pt = False
    size = [129, 97]  # Partial workgroups on both axes.
    worker = tileink.Worker(backend)
    cache = tileink.SceneCache(worker.root)

    def export():
        graph = bpy.context.evaluated_depsgraph_get()
        return cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)

    def render(history, reset=False):
        req = export()
        req["reset"] |= reset
        worker.start(req)
        pixels, reply = worker.receive()
        pt = reply["restir_pt"]
        if "restir_pt" in req:
            assert pt == dict(req["restir_pt"], history_index=history), reply
        else:
            assert pt is None, reply
        assert reply["path_roulette"] and np.isfinite(pixels).all()
        assert (pixels[:, :, 3] == 1).all() and pixels[:, :, :3].max() > 0
        return pixels, reply

    try:
        base, _ = render(None, reset=True)
        settings.restir_pt = True
        settings.restir_spatial, settings.restir_history = True, 1
        current, _ = render(0)
        assert not np.array_equal(base, current)
        render(1)
        render(0, reset=True)
        settings.restir_spatial = False
        render(0)
        render(1)
        settings.restir_history = 0
        try:
            export()
        except ValueError as exc:
            assert "ReSTIR PT" in str(exc)
        else:
            raise AssertionError("Expected a nonempty reuse scheme")
        settings.restir_spatial = True
        render(None)
        settings.samples = 2
        assert "restir_pt" not in export()
        settings.samples, settings.mode = 1, "Hybrid"
        assert "restir_pt" not in export()
        settings.mode, settings.cache = "Path", "Orca"
        assert "restir_pt" not in export()
        settings.cache, settings.restir_pt = "Off", False
        restored, _ = render(None, reset=True)
        assert np.array_equal(base, restored)
        settings.restir_pt, settings.restir_history = True, 1
        for mode in ["Reblur"] + (["RR_F"] if "--rr" in sys.argv else []):
            settings.filter = mode
            for index in (0, 1):
                _, reply = render(index)
                assert reply["history_index"] == index, reply
                if mode == "RR_F":
                    assert reply["rr_preset_hint"] == "F"
    finally:
        worker.close()
    print("PASS ReSTIR PT Enhanced", backend, flush=True)


def check_raw_sequence(scene):
    # Blender can recreate its RenderEngine after every frame. Temporal
    # resampling also needs a live worker when no denoiser is selected.
    scene.tileink.filter = "Off"
    scene.tileink.restir_pt = True
    scene.tileink.restir_history = 1
    scene.render.resolution_x, scene.render.resolution_y = 129, 97
    scene.render.resolution_percentage = 100
    scene.frame_start, scene.frame_end = 1, 3
    first = scene.camera
    second = first.copy()
    scene.collection.objects.link(second)
    start = scene.timeline_markers.new("Start", frame=1)
    start.camera = first
    cut = scene.timeline_markers.new("Cut", frame=3)
    cut.camera = second
    indices = []
    receive = tileink.Worker.receive

    def observe(worker):
        pixels, reply = receive(worker)
        indices.append(reply["restir_pt"]["history_index"])
        return pixels, reply

    try:
        tileink.Worker.receive = observe
        # Blender treats braces and '#' in some sandbox temp roots as
        # path templates. Use a disposable subdirectory under the build tree.
        output = Path(__file__).resolve().parents[2] / "target"
        output.mkdir(exist_ok=True)
        with TemporaryDirectory(dir=output, prefix="restir-pt-") as tmp:
            scene.render.filepath = str(Path(tmp, "raw"))
            assert "FINISHED" in bpy.ops.render.render(animation=True)
        assert indices == [0, 1, 0], indices
        assert not tileink._animation_sessions
    finally:
        tileink.Worker.receive = receive
        scene.timeline_markers.remove(cut)
        scene.timeline_markers.remove(start)
        scene.camera = first
        bpy.data.objects.remove(second, do_unlink=True)
    print("PASS raw temporal sequence", indices, flush=True)


tileink.register()
try:
    scene = bpy.context.scene
    scene.render.engine = "TILEINK"
    assert not scene.tileink.restir_pt
    bpy.ops.mesh.primitive_plane_add(size=20, location=(0, 0, -1.001))
    for api in ("dx12", "vulkan"):
        check(api)
        check_raw_sequence(scene)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
