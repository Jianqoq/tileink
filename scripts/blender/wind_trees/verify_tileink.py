"""Focused check of a generated, animated specimen through the Tileink bridge.

Run after opening the .blend in a clean background Blender with no auto-exec.
Arguments after -- are the folder containing the unpacked add-on, backend,
species and output directory. The worker binaries come only from that folder.
"""

import bpy
import json
import os
from pathlib import Path
import sys
import tempfile
import numpy as np


def verify(addons, backend, species, out):
    sys.path.insert(0, str(addons))
    import tileink
    from tileink.scene import uses_uv

    sc = bpy.context.scene
    assert backend in ("dx12", "vulkan")
    assert species in ("Oak", "Willow", "Pine")
    out.mkdir(exist_ok=True, parents=True)
    tempfile.tempdir = str(out)
    os.environ["TILEINK_BLENDER_" + backend.upper()] = str(addons / "tileink" / "bin" / (backend + ".exe"))
    result = {"backend": backend, "species": species, "frames": []}
    tileink.register()
    work = None
    try:
        settings = sc.tileink
        sc.render.engine = "TILEINK"
        settings.backend = backend
        settings.filter = "Off"
        settings.mode = "Path"
        settings.samples = 1
        settings.bounces = 6
        settings.ray_geometry = "Tileink"
        settings.lod_mode = "Original"
        for o in sc.objects:
            if o.type not in ("CAMERA", "LIGHT") and o.get("species") != species:
                o.hide_viewport = True
        parts = [o for o in sc.objects if o.get("species") == species]
        assert len(parts) == 3
        target = next(o for o in parts if o.get("part") == "Framework")
        assert uses_uv(target.data.materials[0])
        result["triangles"] = sum(len(o.data.polygons) for o in parts)
        cam = {"Oak": "14", "Pine": "15", "Willow": "16"}[species]
        sc.camera = next(o for o in sc.objects if o.type == "CAMERA" and o.name.startswith(cam))
        work = tileink.Worker(backend)
        cache = tileink.SceneCache(work.root)

        def changed(scene, graph):
            if scene == sc:
                cache.invalidate(graph)

        bpy.app.handlers.depsgraph_update_post.append(changed)
        try:
            prior = None
            for frame in (1, 34):
                sc.frame_set(frame)
                bpy.context.view_layer.update()
                dg = bpy.context.evaluated_depsgraph_get()
                size = [1920, 1080]
                cache.invalidate(dg)
                request = cache.export(dg, tileink.camera_for(dg.scene_eval, dg, size), size)
                objects = request["objects"]
                poses = [o["pose"] for o in objects]
                geom = [o["geometry"] for o in objects]
                topo = [o["topology"] for o in objects]
                row = dict(
                    frame=frame,
                    reset=bool(request["reset"]),
                    poses=poses,
                    geometry=geom,
                    topology=topo,
                    textures=[im["size"] for im in request["images"]],
                    warnings=sorted(cache.warnings),
                )
                print("EXPORTED", row, flush=True)
                assert sum(o["material"]["count"] for o in objects) == 3 * result["triangles"]
                assert all(poses) and any(topo) and all("texture" in o["material"] for o in objects)
                if prior:
                    assert poses == prior["poses"] and topo == prior["topology"]
                    assert all(x != y for x, y in zip(geom, prior["geometry"]))
                    assert not row["reset"]
                else:
                    assert row["reset"]
                work.start(dict(request, single_frame=False))
                pixels, reply = work.receive()
                rgb = pixels[:, :, :3]
                assert np.isfinite(pixels).all() and rgb.std() > 0.001
                row.update(mean=float(rgb.mean()), uploaded=int(reply["uploaded"]))
                print("RENDERED", backend, row["mean"], row["uploaded"], flush=True)
                result["frames"].append(row)
                prior = row
                rendered = bpy.data.images.new(
                    "Native frame", width=size[0], height=size[1], float_buffer=True, alpha=True
                )
                rendered.pixels.foreach_set(pixels.ravel())
                rendered.save_render(filepath=str(out / f"{species}-{backend}-{frame:03}.png"), scene=sc)
                bpy.data.images.remove(rendered)
        finally:
            bpy.app.handlers.depsgraph_update_post.remove(changed)
    finally:
        if work is not None:
            work.close()
        sc.render.engine = "CYCLES"
        tileink.unregister()
    (out / f"{species}-{backend}.json").write_text(
        json.dumps(result, ensure_ascii=False, indent=2), encoding="utf8"
    )
    print("Verified animated specimen", species, backend, flush=True)


if __name__ == "__main__":
    if not bpy.app.background:
        raise RuntimeError("A separate background process is required")
    folder, api, kind, destination = sys.argv[sys.argv.index("--") + 1 :]
    verify(Path(folder).resolve(), api, kind, Path(destination).resolve())
