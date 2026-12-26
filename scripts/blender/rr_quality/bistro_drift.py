"""Optional native replay for the distant Bistro window, using local assets only."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np

import cases
import metrics


SCENE = "e9a92ae71427a1cd76aac83148fc236dbf55ef827f46af8c76e2307856e81d00"
CYCLES = "d655091df044cb768c5fd10d59606d7e00dd45e14b9ab2599ac509d98835e638"
LIMITS = Path(__file__).with_name("bistro_drift.csv")
# View-space translation per step to the shared reference pose. The view
# looks down -Z, so a more negative initial Z moves toward the window.
MOTIONS = {
    "bistro_drift": (12, .01125),
    "bistro_approach": (14, -.012),
    "bistro_retreat": (14, .012),
    # At 8 m/s and 100 frames per second the two layers move more than
    # one pixel apart per step. Cover both sides of a disocclusion.
    "bistro_fast_approach": (14, -.080),
    "bistro_fast_retreat": (14, .080),
}
# Crop with a border for inspecting the frame as well as the two layers.
WINDOW = np.s_[80:255, 1400:1580, :3]
REGIONS = dict(reflection_a=(56, 109, 80, 133), reflection_b=(87, 107, 111, 127),
               curtain_a=(56, 76, 80, 94), curtain_b=(87, 75, 111, 94),
               with_frame=(48, 28, 121, 148))


def verify(path, digest):
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise ValueError(f"Different fixture or pose in {path}")


def replay(worker, scene, scratch, spp, motion):
    axis, step = MOTIONS[motion]
    request = json.loads(scene.read_bytes())
    request.update(size=list(cases.SIZE), samples=spp, bounces=cases.BOUNCES, mode="Path",
                   filter="RR_RTXPT_F", reset=True, path_roulette=True, roulette_threshold=.25,
                   trace_percent=100, cache="Off", time=0.)
    view = request["view"][:]
    images = {}
    with subprocess.Popen([str(worker.resolve()), "--blender", str(scratch)],
                          env=dict(os.environ, TILEINK_BLENDER_PROFILE="1"),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
        try:
            for frame in range(61):
                # The final moving frame and the held frame have identical
                # camera matrices. Both can use the same Cycles endpoint.
                request["view"][axis] = view[axis] + step * min(16, max(0, 48-frame))
                request["timing_only"] = frame not in (48, 60)
                child.stdin.write(json.dumps(request, separators=(",", ":")) + "\n")
                child.stdin.flush()
                info = next((json.loads(line[8:]) for line in child.stdout
                             if line.startswith("TILEINK ")), {})
                if (info.get("history_index"), info.get("rr_preset_hint"),
                        info.get("trace_percent")) != (frame, "F", 100):
                    raise RuntimeError(f"Invalid RR frame {frame}: {info}")
                if not request["timing_only"]:
                    image = np.fromfile(scratch/"linear.rgba", "<f4").reshape(1080, 1920, 4)
                    images[frame] = image[WINDOW].copy()
                request.update(reset=False, reuse_objects=True, objects=[])
        finally:
            child.stdin.close()
    if child.returncode:
        raise RuntimeError(f"Worker exited with {child.returncode}")
    return images


def score(images, reference, backend, spp, motion):
    rows = {}
    for frame in (48, 60):
        # Nonconsecutive frames. No adjacent-frame delta can be inferred.
        values, _ = metrics.measure(images[frame], reference, REGIONS, None)
        rows.update({(backend, spp, motion, frame, k): v for k, v in values.items()})
    return rows


def measure(scene, reference, backends, samples=cases.SAMPLES, motions=MOTIONS):
    verify(scene, SCENE)
    verify(reference, CYCLES)
    target = np.fromfile(reference, "<f4").reshape(1080, 1920, 4)[WINDOW].copy()
    rows = {}
    with tempfile.TemporaryDirectory(dir=scene.parent.parent) as folder:
        scratch = Path(folder)
        # Link the immutable input buffers only. Never share worker outputs.
        for item in scene.parent.iterdir():
            if item.is_file() and (item.name == "environment.f32" or
                    (item.stem.isnumeric() and item.suffix in {".bin", ".bc7", ".rgba", ".f32"})):
                (scratch/item.name).hardlink_to(item)
        for backend in backends:
            worker = Path(os.environ[f"TILEINK_BLENDER_{backend.upper()}"])
            for spp in samples:
                for motion in motions:
                    images = replay(worker, scene, scratch, spp, motion)
                    rows.update(score(images, target, backend, spp, motion))
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scene", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("--backend", nargs="+", choices=cases.BACKENDS, default=cases.BACKENDS)
    parser.add_argument("--motion", nargs="+", choices=MOTIONS, default=list(MOTIONS))
    args = parser.parse_args()
    actual = measure(args.scene.resolve(), args.reference, args.backend, motions=args.motion)
    limits = metrics.read(LIMITS)
    expected = {(api, spp, motion, frame, region)
                for api in cases.BACKENDS for spp in cases.SAMPLES
                for motion in MOTIONS for frame in (48, 60) for region in REGIONS}
    selected = {k for k in expected if k[0] in args.backend and k[2] in args.motion}
    if limits.keys() != expected or actual.keys() != selected:
        raise ValueError("Incomplete Bistro comparison")
    for values in limits.values():
        if values[-1] is not None or not all(np.isfinite(v) and v >= 0 for v in values[:-1]):
            raise ValueError("Invalid Bistro limit")
    _, failures = metrics.compare(actual, limits)
    for failure in failures:
        print(*failure)
    print(f"{len(failures)} RR limits exceeded across {len(actual)} measurements")
    raise SystemExit(int(bool(failures)))
