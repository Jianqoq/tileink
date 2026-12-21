"""Run with Blender --factory-startup -b --python-exit-code 1 -P scripts/blender/test_orca.py.

Set TILEINK_BLENDER_DX12 and TILEINK_BLENDER_VULKAN to the release workers.
Pass -- --rr to check RR history, fused primary hits and sampling fallbacks.
"""
import os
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
    settings.bounces = 6
    settings.filter = "Off"
    settings.orca_voxel_size = 0.125
    worker = tileink.Worker(backend)
    scene = tileink.SceneCache(worker.root)
    size = [321, 181]

    def export(cache, percent=6.25):
        settings.cache = cache
        settings.orca_seed_percent = percent
        graph = bpy.context.evaluated_depsgraph_get()
        request = scene.export(graph, tileink.camera_for(graph.scene_eval, graph, size), size)
        assert request["cache"] == cache
        if cache == "Orca":
            assert request["orca_seed_percent"] == percent
            assert request["orca_voxel_size"] == 0.125
        else:
            assert "orca_seed_percent" not in request and "orca_voxel_size" not in request
        return request

    def draw(request, **changes):
        worker.start(dict(request, **changes))
        pixels, info = worker.receive()
        assert np.isfinite(pixels).all() and (pixels[:, :, 3] == 1).all()
        assert pixels[:, :, :3].max() > 0
        return pixels, info

    try:
        raw = export("Off")
        reference, off = draw(raw, reset=True)
        assert not off["orca_active"] and off["orca_seed_pixels"] is None
        for percent in (3., 6.25, 99., 100.):
            request = export("Orca", percent)
            pixels, info = draw(request, reset=True)
            count = int(percent * np.prod(size) / 100. + .5)
            assert info["orca_seed_pixels"] == count, info
            assert info["orca_active"] == (percent < 100.), info
            assert abs(info["orca_effective_percent"] - 100. * count / np.prod(size)) < 1e-6
            assert info["orca_voxel_size"] == 0.125
            if percent == 100.:
                assert np.array_equal(pixels, reference)
            if percent == 6.25:
                assert not np.array_equal(pixels, reference), "No diffuse suffix was reused"
            if percent == 99.:
                # Changing roulette may affect consumers, never the shared seed radiance.
                active, combined = draw(request, reset=True, path_roulette=True,
                                        roulette_threshold=1.)
                assert combined["path_roulette"] and combined["orca_active"], combined
                assert np.count_nonzero(np.any(pixels != active, axis=-1)) <= np.prod(size) - count
        default = export("Orca")
        del default["orca_seed_percent"], default["orca_voxel_size"]
        _, info = draw(default, reset=True)
        assert info["orca_seed_percent"] == 6.25 and info["orca_voxel_size"] == 0.0625
        for changes in (dict(orca_seed_percent=0.), dict(orca_seed_percent=101.),
                        dict(orca_voxel_size=0.), dict(samples=2), dict(bounces=1),
                        dict(mode="Hybrid")):
            try:
                draw(default, **changes)
            except RuntimeError as error:
                assert any(t in str(error) for t in ("ORCA", "frame cache")), error
            else:
                raise AssertionError(changes)
        full = export("Orca", 100.)
        a, _ = draw(raw, samples=2, reset=True)
        b, info = draw(full, samples=2, reset=True)
        assert not info["orca_active"] and np.array_equal(a, b)
        if "--rr" in sys.argv:
            for history, request in enumerate((raw, full, raw)):
                _, info = draw(request, filter="RR_F", reset=history == 0)
                assert info["history_index"] == history and not info["orca_active"], info
            _, info = draw(default, filter="RR_F", reset=False)
            assert info["history_index"] == 0 and info["orca_active"], info
            for history in (0, 1):
                _, info = draw(default, filter="RR_F", reset=False, path_roulette=True)
                assert info["history_index"] == history, info
                assert info["orca_active"] and info["path_roulette"], info

            # A mapped surface lit by a sun and an environment can write RR
            # directly. Check both the opaque and the single cutout producer.
            env = scene.allocate()
            np.full((4, 8, 3), 0.2, dtype="<f4").tofile(worker.root / "environment.f32")
            mapped = dict(default, filter="RR_F", environment=dict(id=env, size=[8, 4]),
                          lights=[[{"Directional": {"direction": [0., 0., -1.]}}, [2.] * 3]])
            # The fixed sampler requires a power-of-two atlas pitch. A 4x4
            # image occupies a 27-texel row after the sentinel and both mip chains.
            # Only the plane has the repeating corner UVs supported by the
            # packed mask. The default cube uses a non-periodic UV layout.
            for side, shape, fused in [(128, None, True), (128, "plane", True),
                                       (128, "cube", False), (4, None, False)]:
                texture = scene.allocate()
                texels = np.full((side, side, 4), 255, dtype="u1")
                if shape:
                    texels[side // 4:3 * side // 4, :, 3] = 0
                texels.tofile(worker.root / f"{texture}.rgba")
                mapped["images"] = [dict(id=texture, size=[side, side])]
                objects = [dict(o, material=dict(o["material"], texture=0)) for o in mapped["objects"]]
                if shape:
                    target = next(o for o in objects if (o["material"]["count"] == 6) == (shape == "plane"))
                    target.update(alpha_cutoff=0.5, thin_diffuse=0.6)
                for active in (False, True):
                    _, info = draw(mapped, objects=objects, path_roulette=active, reset=True)
                    stages = info["timing"]["stages_ms"]
                    assert info["path_roulette"] is active and info["orca_active"], info
                    assert ("Primary visibility" not in stages) == fused, (backend, side, shape, active, stages)
                    assert "Raster visibility" not in stages, stages
                    assert "Ray transport" in stages and "Ray filter" in stages, stages
    finally:
        worker.close()
    print("PASS ORCA", backend, flush=True)


if "--rr" in sys.argv:
    os.environ["TILEINK_BLENDER_PROFILE"] = "1"

tileink.register()
try:
    scene = bpy.context.scene
    scene.render.engine = "TILEINK"
    assert scene.tileink.cache == "Off"
    assert [(v.identifier, v.value) for v in scene.tileink.bl_rna.properties["cache"].enum_items] == [("Off", 0), ("Orca", 3)]
    assert scene.tileink.orca_seed_percent == 6.25 and scene.tileink.orca_voxel_size == 0.0625
    bpy.ops.mesh.primitive_plane_add(size=20, location=(0, 0, -1.001))
    for api in ("dx12", "vulkan"):
        exercise(api)
finally:
    bpy.context.scene.render.engine = "CYCLES"
    tileink.unregister()
