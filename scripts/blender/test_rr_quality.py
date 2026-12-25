"""Blender entry point for the native 1080p Path RR F image regressions."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import sys

import bpy
import numpy as np

ROOT = Path(__file__).resolve().parent
SUITE = ROOT / "rr_quality"
REF = SUITE / "reference"
sys.path[:0] = [str(ROOT), str(SUITE)]
import tileink
import cases
import metrics
import scenes


def renderer_hashes(backends):
    """Identify stale worker builds without publishing host-specific paths."""
    hashes = {}
    for backend in backends:
        default = Path(tileink.__file__).parent / "bin" / (backend + ".exe")
        path = Path(os.getenv("TILEINK_BLENDER_" + backend.upper()) or default)
        hashes[backend] = hashlib.sha256(path.read_bytes()).hexdigest()
    bridge = os.getenv("TILEINK_DLSS_RR")
    if bridge and Path(bridge).is_file():
        hashes["rr_bridge"] = hashlib.sha256(Path(bridge).read_bytes()).hexdigest()
    return hashes


def references(name, manifest):
    result = {}
    for frame in set(cases.POSES[name].values()):
        path = REF / cases.ref_name(name, frame)
        if hashlib.sha256(path.read_bytes()).hexdigest() != manifest["images"][path.name]:
            raise ValueError(f"Cycles reference changed: {path.name}")
        im = bpy.data.images.load(str(path), check_existing=False)
        try:
            if tuple(im.size) != cases.SIZE or not im.is_float or im.channels != 4:
                raise ValueError(f"Expected a linear 1080p Cycles EXR: {path.name}")
            data = np.empty((cases.SIZE[1], cases.SIZE[0], 4), np.float32)
            im.pixels.foreach_get(data.ravel())
            if not np.all(data[:, :, 3] == 1) or not np.isfinite(data).all():
                raise ValueError(f"Invalid pixels in {path.name}")
            result[frame] = data[::-1, :, :3].copy()
        finally:
            bpy.data.images.remove(im)
    return result


def save_frame(path, pixels, scene):
    img = bpy.data.images.new(path.stem, *cases.SIZE, alpha=True, float_buffer=True)
    try:
        img.pixels.foreach_set(pixels.ravel())
        img.update()
        fmt = scene.render.image_settings
        fmt.file_format, fmt.color_mode, fmt.color_depth = "OPEN_EXR", "RGB", "16"
        img.save_render(str(path), scene=scene)
    finally:
        bpy.data.images.remove(img)


def run_case(name, api, spp, refs, capture):
    scene = scenes.create(name)
    options = scene.tileink
    options.backend, options.filter = api, "RR_RTXPT_F"
    options.bounces, options.samples = cases.BOUNCES, spp
    options.path_roulette = False
    options.cache, options.lod_mode = "Off", "Original"
    options.ray_geometry, options.tlas_mode = "Tileink", "Standard"
    poses = cases.POSES[name]
    rows, previous = {}, None
    worker = tileink.Worker(api)
    try:
        cache = tileink.SceneCache(worker.root)
        for frame in range(1, max(poses)+1):
            scenes.pose(name, frame)
            graph = bpy.context.evaluated_depsgraph_get()
            size = list(cases.SIZE)
            camera = tileink.camera_for(graph.scene_eval, graph, size)
            request = cache.export(graph, camera, size)
            if cache.warnings:
                raise ValueError(f"Material fallback in {name}: {cache.warnings}")
            if (request["samples"], request["mode"], request["filter"], request["bounces"]) != (
                    spp, "Path", "RR_RTXPT_F", cases.BOUNCES):
                raise ValueError("Unexpected sampling configuration")
            if name == "relight" and frame > 1 and request["reset"]:
                raise RuntimeError(f"Unexpected camera reset on a lighting edit at frame {frame}")
            worker.start(request)
            pixels, info = worker.receive()
            if (info["history_index"] != frame-1 or info["rr_preset_hint"] != "F"
                    or info["path_roulette"] or info["orca_active"]
                    or info["tlas_mode"] != "Standard"
                    or info["ray_geometry"] != "Tileink" or info["lod_error_pixels"] != 0
                    or info["lod_instances"] or info["ray_clusters"] or info["lod_pages"]
                    or any(info["mega_geometry_usage"].values()) or not info["plugins"]):
                raise RuntimeError(f"Expected continuous RR F in {name} frame {frame}: {info}")
            if name in cases.LIGHT_CASES:
                expected = frame - 1
                if info.get("nee_at_history_index") != expected:
                    raise RuntimeError(f"Unexpected NEE-AT history on frame {frame}: {info}")
            image = pixels[::-1, :, :3]
            if frame in poses:
                errors, previous = metrics.measure(image, refs[poses[frame]],
                                                   metrics.rectangles(name), previous)
                for region, scores in errors.items():
                    rows[api, spp, name, frame, region] = scores
                if capture:
                    save_frame(capture / f"{name}-{frame:02d}-{api}-{spp}.exr", pixels, scene)
            elif frame+1 in poses and frame+1 != min(poses):
                # Compare consecutive frames even if only the second is scored.
                previous = (image - refs[cases.pose_id(name, frame)]) @ metrics.LUMA
    finally:
        worker.close()
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", nargs="+", choices=cases.POSES)
    parser.add_argument("--backend", nargs="+", choices=cases.BACKENDS, default=cases.BACKENDS)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--save-images", action="store_true", help="Save measured RR frames as EXR")
    parser.add_argument("--check", action="store_true", help="Compare without tightening source limits")
    args = parser.parse_args(sys.argv[sys.argv.index("--")+1:] if "--" in sys.argv else [])
    args.case = cases.select_cases(args.case)
    if "--case" not in sys.argv:
        for name in cases.POSES.keys() - set(args.case):
            print(f"Skipping {name}: local fixture missing.", flush=True)
    if len(set(args.case)) != len(args.case) or len(set(args.backend)) != len(args.backend):
        parser.error("Repeated cases or backends would overwrite an earlier result")
    directory = ROOT.parents[1] / "target/rr-quality"
    run = (args.output or directory / datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S.%fZ")).resolve()
    run.mkdir(parents=True, exist_ok=False)
    print("RR records", run, flush=True)
    manifest = json.loads((REF / "manifest.json").read_text(encoding="utf-8"))
    files = {cases.ref_name(s, f) for s, frames in cases.POSES.items() for f in frames}
    if (manifest["images"].keys() != files or manifest["size"] != list(cases.SIZE)
            or manifest.get("overrides", {}) != cases.REFERENCE_OVERRIDES
            or manifest["samples"] != cases.CYCLES_SPP or manifest["bounces"] != cases.BOUNCES
            or manifest["engine"] != "CYCLES" or manifest["denoising"] or manifest["adaptive"]
            or manifest["filter"] != "BOX"):
        raise ValueError("Reference set and RR cases disagree")
    # Keep the input identity with failure reports and new limits. Comparisons
    # are made from the live float pixels before any optional EXR conversion.
    inputs = {
        "blender": bpy.app.version_string, "cases": args.case, "backends": args.backend,
        "size": cases.SIZE, "samples": cases.SAMPLES, "bounces": cases.BOUNCES,
        "frames": cases.RUN_FRAMES, "filter": "RR_RTXPT_F", "mode": "Path",
        "renderer_sha256": renderer_hashes(args.backend),
        "reference_sha256": hashlib.sha256((REF / "manifest.json").read_bytes()).hexdigest(),
        "limits_sha256": hashlib.sha256((SUITE / "best.csv").read_bytes()).hexdigest(),
    }
    (run / "inputs.json").write_text(json.dumps(inputs, indent=2) + "\n", encoding="utf-8")
    tileink.register()
    rows = {}
    try:
        for name in args.case:
            refs = references(name, manifest)
            for api in args.backend:
                for spp in cases.SAMPLES:
                    print(name, api, spp, "SPP", flush=True)
                    rows.update(run_case(name, api, spp, refs, run if args.save_images else None))
    finally:
        tileink.unregister()
    metrics.check_table(rows, metrics.expected_keys(args.case, args.backend))
    metrics.write(run / "measured.csv", rows)
    if renderer_hashes(args.backend) != inputs["renderer_sha256"]:
        raise RuntimeError("Renderer binaries changed while rendering. Rebuild and rerun.")
    path = SUITE / "best.csv"
    if hashlib.sha256(path.read_bytes()).hexdigest() != inputs["limits_sha256"]:
        raise RuntimeError("RR limits changed while rendering. See measured.csv and rerun.")
    limits = metrics.read(path)
    metrics.check_table(limits, metrics.expected_keys(cases.POSES, cases.BACKENDS))
    best, failures = metrics.compare(rows, limits)
    metrics.write(run / "best.csv", best)
    if failures:
        (run / "failures.json").write_text(json.dumps(failures, indent=2), encoding="utf-8")
        for *key, value, limit in failures[:12]:
            print("FAIL", *key, value, ">", limit)
        raise RuntimeError(f"{len(failures)} RR regressions. See {run}")
    if not args.check:
        metrics.tighten(path, limits, best)
    count = sum(v is not None for values in rows.values() for v in values)
    print(f"PASS {count} RR limits in {len(rows)} comparisons. See {run}", flush=True)


if __name__ == "__main__":
    main()
