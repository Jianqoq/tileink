"""Check static Bistro details against a local, corrected Cycles capture."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import numpy as np

import cases
import metrics


FRAME = 59
CROP = (608, 348, 1620, 918)
CYCLES = "0b5dc3fbe3deca830bc991ec4924e58c413d3eb943b9e5ee63432d57f58aa6a3"
SCENE = "d8ed38f0c954e222069e020d333713d01e83f1fdb1497dfd68571f14fcd775a1"
ASSETS = "8d285276dd8faa15926cd4dcafcb03a198bbdaa8dadde182e717527be3eeb5fb"
LIMITS = Path(__file__).with_name("bistro_static.csv")
BOXES = {
    "paving": (1185, 721, 1596, 888),
    "north_menu": (619, 365, 732, 576),
    "south_menu": (1012, 433, 1078, 597),
    "restaurant": (840, 429, 944, 700),
    "rear_door": (1224, 476, 1384, 621),
    "post_shadow": (1345, 874, 1420, 911),
    "menu_foot_shadow": (1448, 804, 1541, 861),
}


def stage_inputs(assets, scratch):
    digest = hashlib.sha256()
    for path in sorted(assets.iterdir(), key=lambda p: p.name):
        numeric = path.stem.isdecimal() and path.suffix in {".bin", ".bc7", ".rgba", ".f32"}
        if not path.is_file() or not (numeric or path.name == "environment.f32"):
            continue
        digest.update(path.name.encode("ascii") + b"\0")
        with path.open("rb") as source:
            digest.update(hashlib.file_digest(source, "sha256").digest())
        dest = scratch / path.name
        try:
            dest.hardlink_to(path)
        except OSError:
            shutil.copyfile(path, dest)
    if digest.hexdigest() != ASSETS:
        raise ValueError("The Bistro geometry, textures or environment changed")


def replay(worker, scratch, scene, spp):
    request = dict(scene, size=list(cases.SIZE), samples=spp, bounces=cases.BOUNCES,
                   mode="Path", filter="RR_RTXPT_F", trace_percent=100, time=0.,
                   reset=True, reuse_objects=False, single_frame=False,
                   cache="Off", path_roulette=True, roulette_threshold=.25)
    with subprocess.Popen([str(worker), "--blender", str(scratch)],
                          env=dict(os.environ, TILEINK_BLENDER_PROFILE="1"),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
        try:
            for frame in range(FRAME + 1):
                request["timing_only"] = frame != FRAME
                child.stdin.write(json.dumps(request, separators=(",", ":")) + "\n")
                child.stdin.flush()
                info = next((json.loads(line[8:]) for line in child.stdout
                             if line.startswith("TILEINK ")), {})
                if (info.get("history_index"), info.get("rr_preset_hint"),
                        info.get("trace_percent")) != (frame, "F", 100):
                    raise RuntimeError(f"Invalid RR frame {frame}: {info}")
                request.update(reset=False, reuse_objects=True, objects=[])
        finally:
            child.stdin.close()
    if child.returncode:
        raise RuntimeError(f"Worker exited with {child.returncode}")


def capture(scene, assets, folder):
    payload = scene.read_bytes()
    if hashlib.sha256(payload).hexdigest() != SCENE:
        raise ValueError("The Bistro scene does not match the recorded pose and lights")
    folder.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="bistro-static-", dir=folder) as directory:
        scratch = Path(directory).resolve()
        stage_inputs(assets, scratch)
        for backend in cases.BACKENDS:
            worker = Path(os.environ[f"TILEINK_BLENDER_{backend.upper()}"]).resolve(strict=True)
            for spp in cases.SAMPLES:
                replay(worker, scratch, json.loads(payload), spp)
                shutil.copyfile(scratch / "linear.rgba", folder / f"{backend}-{spp}-{FRAME}.rgba")


def measure(folder, reference):
    x0, y0, x1, y1 = CROP
    payload = reference.read_bytes()
    if hashlib.sha256(payload).hexdigest() != CYCLES:
        raise ValueError("The Bistro reference does not match the corrected 4096 SPP pose")
    ref = np.frombuffer(payload, "<f4").reshape(y1 - y0, x1 - x0, 3)
    regions = {
        key: (left - x0, top - y0, right - x0, bottom - y0)
        for key, (left, top, right, bottom) in BOXES.items()
    }
    rows = {}
    for backend in cases.BACKENDS:
        for spp in cases.SAMPLES:
            path = folder / f"{backend}-{spp}-{FRAME}.rgba"
            pixels = np.fromfile(path, "<f4").reshape(*cases.SIZE[::-1], 4)
            scores, _ = metrics.measure(pixels[y0:y1, x0:x1, :3], ref, regions, None)
            for region, score in scores.items():
                rows[backend, spp, "bistro_static", FRAME, region] = score
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("captures", type=Path)
    parser.add_argument("--replay", nargs=2, type=Path, metavar=("SCENE_JSON", "ASSET_DIRECTORY"))
    args = parser.parse_args()
    if args.replay:
        capture(*args.replay, args.captures)
    rows = measure(args.captures, args.reference)
    limits = metrics.read(LIMITS)
    if rows.keys() != limits.keys():
        raise ValueError("Incomplete or invalid static Bistro limits")
    for key, row in limits.items():
        if row[-1] is not None or any(
            value is None or not math.isfinite(value) or value < 0 for value in row[:-1]
        ):
            raise ValueError(f"Invalid limit at {key}")
    _, failures = metrics.compare(rows, limits)
    for failure in failures:
        print(*failure)
    print(f"{len(failures)} RR limits exceeded across {len(rows)} static Bistro measurements")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
