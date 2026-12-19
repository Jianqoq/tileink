"""Run in Blender with --factory-startup --background --python-exit-code 1."""
from pathlib import Path
import os
import sys
import tempfile

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tileink


def check_palette(worker, request, sdk):
    # Two slots stay in the palette. Only the visible cube changes its binding.
    cube, water = sorted(request["objects"], key=lambda o: o["material"]["count"])
    offscreen = list(cube["model"])
    offscreen[12] += 100.
    a = dict(cube["material"], color=[.9, .1, .1], glass=False)
    b = dict(a, color=[.1, .1, .9])
    visible = dict(cube, material=a)
    objects = [dict(cube, id=max(cube["id"], water["id"]) + 1, model=offscreen, material=a),
               dict(water, material=dict(b, count=water["material"]["count"])), visible]

    def render(rows, history):
        worker.start(dict(request, objects=objects, filter="RR_F" if sdk else "Off", reset=False))
        pixels, info = worker.receive()
        assert info["material_rows"] == rows and info["uploaded"] == 0, info
        assert not sdk or info["history_index"] == history, info
        return pixels

    red = render(2, 0)
    render(2, 1)
    visible["material"] = b
    blue = render(2, 0)
    assert not np.array_equal(red, blue)
    render(2, 1)
    visible["material"] = dict(b, glass=True)
    glass = render(3, 0)
    assert not np.array_equal(blue, glass)
    visible["material"] = b
    restored = render(2, 0)
    if sdk:
        # Even repeated RR resets with no edits can give different pixels.
        def distance(reference):
            return np.abs(restored - reference).mean()
        assert distance(blue) < min(distance(red), distance(glass))
    else:
        assert np.array_equal(blue, restored)
    # A zero-weight thin sheet still requires two-sided shading.
    visible["thin_diffuse"] = 0.
    render(3, 0)


def exercise(api, sdk):
    scene = bpy.context.scene
    scene.tileink.backend = api
    water = bpy.data.objects["Water"]
    ocean = water.modifiers["Waves"]
    worker = tileink.Worker(api)
    cache = tileink.SceneCache(worker.root)

    def invalidate(scene, graph):
        cache.invalidate(graph)

    def frame(uploads, method="Off", samples=1, *, single_frame=False, history=None):
        graph = bpy.context.evaluated_depsgraph_get()
        size = [320, 180]
        request = cache.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)
        request["filter"] = method
        request["samples"] = samples
        request["single_frame"] = single_frame
        worker.start(request)
        pixels, info = worker.receive()
        print(api, method, samples, info, flush=True)
        assert info["uploaded"] == uploads, info
        if history is not None:
            assert info["history_index"] == history, info
        assert info["plugins"] == int(method != "Off")
        assert info["rr_preset_hint"] == {"RR": "Default", "RR_F": "F"}.get(method)
        assert info["subpixel"] == (samples > 1 and request["cache"] == "Off")
        assert "nrc_training_size" not in request
        assert info["nrc_training_percent"] == request.get("nrc_training_percent")
        if request["cache"] == "Nrc":
            expected_size = {2.: [45, 25], 2.5: [51, 28]}[request["nrc_training_percent"]]
            assert info["nrc_training_size"] == expected_size
            assert abs(info["nrc_effective_percent"] - 100 * np.prod(expected_size) / np.prod(size)) < 1e-6
        else:
            assert info["nrc_training_size"] is None and info["nrc_effective_percent"] is None
        integrated = request["cache"] == "Off" and method == "Off" and samples > 4
        expected = "Integrated" if integrated else "Deferred"
        assert info["direct"] == expected, info
        assert np.isfinite(pixels).all() and pixels[:, :, :3].mean() > 0
        assert (pixels[:, :, 3] == 1.).all()
        return request, pixels

    bpy.app.handlers.depsgraph_update_post.append(invalidate)
    try:
        frame(2)
        scene.camera.location.x += .2
        frame(0)
        bpy.data.objects["Cube"].location.y += .1
        before, a = frame(0)
        ocean.time += 1.
        after, b = frame(1)
        def ids(r):
            return {o["id"]: o["geometry"] for o in r["objects"]}
        assert ids(before).keys() == ids(after).keys()
        assert sum(ids(before)[i] != token for i, token in ids(after).items()) == 1
        assert not after["reset"] and not np.array_equal(a, b)
        assert {o["pose"] for o in before["objects"]} == {o["pose"] for o in after["objects"]}
        assert len(list(worker.root.glob("*.bin"))) == 2
        # A still uses the latest geometry as a new static mesh. Returning
        # to the live view uploads that pose once, independent of denoising.
        frame(1, single_frame=True)
        frame(1)
        frame(0)
        if sdk:
            for method in ("Reblur", "Relax", "RR_F", "RR"):
                frame(0, method, history=0)
                frame(0, method, history=1)
                # Changing the sample count rebuilds the viewport once.
                frame(0, method, 4, history=0)
                frame(0, method, 4, history=1)
                scene.camera.location.x += .1
                frame(0, method, 4, history=2)
                frame(0, method, 4, single_frame=True, history=0)
                frame(0, method, 40, history=0)
                frame(0, method, 40, history=1)
                frame(0, method, history=0)
            for index in range(1, 4):
                ocean.time += .2
                changed, _ = frame(1, "RR", history=index)
                assert not changed["reset"]
            # Filter changes reset history but reuse the exact same pose.
            frame(0)
            frame(0, "RR", history=0)
            ocean.viewport_resolution += 1
            changed, _ = frame(1, "RR", history=0)
            assert changed["reset"]
            ocean.viewport_resolution -= 1
            frame(1)
        settings = scene.tileink
        # Property-only edits must propagate without a frame or geometry change.
        assert settings.nrc_training_percent == 2.
        settings.nrc_training_percent = 2.5
        assert bpy.context.evaluated_depsgraph_get().scene_eval.tileink.nrc_training_percent == 2.5
        settings.nrc_training_percent = 2.
        if sdk and os.environ.get("TILEINK_CACHE"):
            settings.cache = "Nrc"
            for percent in (2., 2.5):
                settings.nrc_training_percent = percent
                for index in range(2):
                    request, _ = frame(0, "RR", history=index)
                    assert request["nrc_training_percent"] == percent
            settings.nrc_training_percent = 2.
            for mode in ("Nrc", "Sharc"):
                settings.cache = mode
                for method in ("Reblur", "Relax", "RR"):
                    frame(0, method, history=0)
                    frame(0, method, history=1)
                frame(0, "RR", 40, history=0)
                frame(0)
            settings.cache = "Off"
            # The bind and last posed geometry are still identical.
            frame(0)
            for percent in (None, 0., -0.1, 100.1):
                bad = dict(request, nrc_training_percent=percent)
                worker.start(bad)
                try:
                    worker.receive()
                except RuntimeError as e:
                    assert "NRC training" in str(e), e
                else:
                    raise AssertionError(f"invalid NRC percentage accepted: {percent}")
        worker.start(dict(after, version=0))
        try:
            worker.receive()
        except RuntimeError as e:
            assert "protocol" in str(e), e
        else:
            raise AssertionError("bad protocol accepted")
        # The child discards the entire failed session, then resumes caching.
        frame(2)
        request, _ = frame(0)
        check_palette(worker, request, False)
        if sdk:
            check_palette(worker, request, True)
    finally:
        bpy.app.handlers.depsgraph_update_post.remove(invalidate)
        worker.close()
    assert not worker.root.exists()
    scene.render.resolution_x = 320
    scene.render.resolution_y = 180
    scene.render.resolution_percentage = 100
    # Blender expands braces in output paths, including some Windows temp paths.
    with tempfile.TemporaryDirectory(dir=Path.cwd()) as tmp:
        scene.render.image_settings.file_format = "OPEN_EXR"
        scene.render.filepath = str(Path(tmp, "ocean.exr"))
        assert "FINISHED" in bpy.ops.render.render(write_still=True)
        image = bpy.data.images.load(scene.render.filepath, check_existing=False)
        try:
            assert tuple(image.size) == (320, 180)
            data = np.empty((180, 320, 4), "f")
            image.pixels.foreach_get(data.ravel())
            assert np.isfinite(data).all() and data[:, :, :3].mean() > 0
        finally:
            bpy.data.images.remove(image)
        if sdk:
            # Exercise Blender's own per-frame engine destruction as well as
            # the long-lived worker protocol tested above.
            scene.render.use_persistent_data = False
            scene.tileink.filter = "RR"
            scene.frame_start, scene.frame_end = 1, 5
            first = scene.camera
            second = first.copy()
            second.location.x += .2
            scene.collection.objects.link(second)
            markers = scene.timeline_markers
            start = markers.new("Start", frame=1)
            start.camera = first
            cut = markers.new("Cut", frame=4)
            cut.camera = second
            scene.render.filepath = str(Path(tmp, "wave"))
            ocean.keyframe_insert("time", frame=1)
            ocean.time += .5
            ocean.keyframe_insert("time", frame=3)
            indices = []
            receive = tileink.Worker.receive

            def observe(w):
                result = receive(w)
                indices.append(result[1]["history_index"])
                return result

            tileink.Worker.receive = observe
            try:
                assert "FINISHED" in bpy.ops.render.render(animation=True)
                assert indices == [0, 1, 2, 0, 1], indices
                assert not tileink._animation_sessions
            finally:
                tileink.Worker.receive = receive
                scene.tileink.filter = "Off"
                markers.remove(cut)
                markers.remove(start)
                scene.camera = first
                bpy.data.objects.remove(second, do_unlink=True)
                water.animation_data_clear()
    print("PASS", api, flush=True)


tileink.register()
try:
    bpy.context.scene.render.engine = "TILEINK"
    bpy.ops.mesh.primitive_plane_add(location=(0, 0, -.8))
    water = bpy.context.object
    water.name = "Water"
    ocean = water.modifiers.new("Waves", "OCEAN")
    ocean.viewport_resolution = ocean.resolution = 4
    ocean.wave_scale = 1.5
    for backend in ("dx12", "vulkan"):
        exercise(backend, "--sdk" in sys.argv)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
