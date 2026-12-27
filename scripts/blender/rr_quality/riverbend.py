"""Reproduce static foliage softness against the local Riverbend 4096 SPP captures."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import numpy as np

import cases
import metrics


LIMITS = Path(__file__).with_suffix(".csv")
CONVERTED_LIMITS = LIMITS.with_name("riverbend_converted.csv")
# Hash all immutable input buffers as well as the scene. Both views share
# a camera but use different geometry and must use different references.
FIXTURES = {
    "Canopy": ("50336281c9f00f41eafb696920c96b29b03956869220ec9b6080937a4be83678",
               "riverbend-uniform-4096.rgba",
               "70eb6fd9d0309156f925596d2dec4f453b612e244f42309c6242a373b1c100b8"),
    "Classic": ("89fda852f5a1cd28f52cafd2e30a92561622b2bbf570dd27e2e741ed63baa06b",
                "classic-uniform-4096.rgba",
                "aeb808fbfb88c8ae11b4b776a1eaca3a44407567030ac7502a086fa51f20dca5"),
}
# Keep the old conversion reproducible. A renderer-only change must be
# measurable without silently restoring missing inputs via a fresh export.
CONVERTED = {
    "Canopy": "93576ef50b1c7893253ceb41b2c4620b992a1ff61b5ac7e9466df03d8bc3a97d",
    "Classic": "03e8fa15f2777a0cd59713f1e75f9f8516ebf11daf0a8f382ef0a5180b3664ac",
}
FRAMES = (30, 61)
REGIONS = dict(full=(0, 0, *cases.SIZE), canopy=(1337, 450, 1760, 716),
               shadow=(120, 505, 337, 763), far=(404, 415, 686, 562),
               cliff=(1040, 191, 1346, 318), water=(749, 644, 816, 670))


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").digest()


def image(path):
    width, height = cases.SIZE
    return np.fromfile(path, "<f4").reshape(height, width, 4)[:, :, :3]


def inputs(folder, scratch, expected):
    checksum = hashlib.sha256()
    for path in sorted(folder.iterdir(), key=lambda p: p.name):
        if path.stem.isnumeric() and path.suffix in {".bin", ".idx", ".rgba"}:
            (scratch / path.name).hardlink_to(path)
        elif path.name != "scene.json":
            continue
        checksum.update(path.name.encode("ascii") + b"\0")
        checksum.update(digest(path))
    if checksum.hexdigest() != expected:
        raise ValueError(f"Different Riverbend geometry, materials or pose in {folder}")
    return folder / "scene.json"


def replay(worker, scene, scratch, spp):
    # The placement list can occupy hundreds of MiB. Stream it once without
    # materializing the objects as Python dictionaries or changing their IDs.
    with scene.open("rb") as source:
        header, sep, _ = source.read(262144).partition(b',"objects":')
    if not sep:
        raise ValueError("Expected a scene with a trailing objects array")
    request = json.loads(header + b"}")
    request.update(size=list(cases.SIZE), samples=spp, bounces=cases.BOUNCES, mode="Path",
                   ray_geometry="Tileink", lod_mode="Original", lod_error_pixels=0.,
                   filter="RR_RTXPT_F", trace_percent=100, cache="Off", reset=True,
                   path_roulette=True, roulette_threshold=.25, queue_ahead=False,
                   single_frame=False, reuse_objects=False)
    images = {}
    with subprocess.Popen([worker, "--blender", scratch], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env=dict(os.environ, TILEINK_BLENDER_PROFILE="1")) as child:
        try:
            for frame in range(1, max(FRAMES) + 1):
                request["timing_only"] = frame not in FRAMES
                data = json.dumps(request, separators=(",", ":")).encode()
                if frame == 1:
                    child.stdin.write(data[:-1])
                    with scene.open("rb") as source:
                        source.seek(len(header))
                        shutil.copyfileobj(source, child.stdin, 1 << 20)
                else:
                    child.stdin.write(data)
                child.stdin.write(b"\n")
                child.stdin.flush()
                info = next((json.loads(line[8:]) for line in child.stdout
                             if line.startswith(b"TILEINK ")), {})
                if (info.get("history_index") != frame - 1 or info.get("rr_preset_hint") != "F"
                        or info.get("trace_percent") != 100 or info.get("ray_geometry") != "Tileink"
                        or not info.get("path_roulette") or info.get("lod_instances") != 0
                        or info.get("orca_active") or info.get("sharc_active")):
                    raise RuntimeError(f"Invalid Riverbend frame {frame}: {info}")
                if not request["timing_only"]:
                    images[frame] = image(scratch / "linear.rgba")
                request.update(reset=False, reuse_objects=True, objects=[])
        finally:
            child.stdin.close()
    if child.returncode:
        raise RuntimeError(f"Worker exited with {child.returncode}")
    return images


def measure(scenes, references, names, backends, *, converted=False):
    rows = {}
    for name in names:
        expected, filename, reference_hash = FIXTURES[name]
        path = references / filename
        if digest(path).hex() != reference_hash:
            raise ValueError(f"Different Cycles reference in {path}")
        reference = image(path)
        with tempfile.TemporaryDirectory(dir=scenes.parent) as folder:
            scratch = Path(folder)
            scene = inputs(scenes / name, scratch, CONVERTED[name] if converted else expected)
            for api in backends:
                worker = Path(os.environ[f"TILEINK_BLENDER_{api.upper()}"]).resolve()
                for spp in cases.SAMPLES:
                    frames = replay(worker, scene, scratch, spp)
                    for frame in FRAMES:
                        # Two well-separated checkpoints, not adjacent images.
                        values, _ = metrics.measure(frames[frame], reference, REGIONS, None)
                        rows.update({(api, spp, name, frame, k): v for k, v in values.items()})
                        print(api, spp, name, frame, "canopy MAE", f"{values['canopy'][0]:.6f}", flush=True)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenes", type=Path)
    parser.add_argument("references", type=Path)
    parser.add_argument("--backend", nargs="+", choices=cases.BACKENDS, default=cases.BACKENDS)
    parser.add_argument("--scene", nargs="+", choices=FIXTURES, default=list(FIXTURES))
    parser.add_argument("--converted", action="store_true",
                        help="Use the static color export and its separate error limits")
    parser.add_argument("--output", type=Path, help="New CSV for the measured errors")
    args = parser.parse_args()
    if args.output and args.output.resolve() in (LIMITS.resolve(), CONVERTED_LIMITS.resolve()):
        parser.error("The measurement output must be separate from the saved limits")
    limits = metrics.read(CONVERTED_LIMITS if args.converted else LIMITS)
    actual = measure(args.scenes.resolve(), args.references, args.scene, args.backend,
                     converted=args.converted)
    if args.output:
        metrics.write(args.output, actual)
    expected = {(api, spp, name, frame, region) for api in cases.BACKENDS for spp in cases.SAMPLES
                for name in FIXTURES for frame in FRAMES for region in REGIONS}
    selected = {k for k in expected if k[0] in args.backend and k[2] in args.scene}
    if limits.keys() != expected or actual.keys() != selected:
        raise ValueError("Incomplete Riverbend comparison")
    for values in limits.values():
        if values[-1] is not None or not all(np.isfinite(v) and v >= 0 for v in values[:-1]):
            raise ValueError("Invalid Riverbend limit")
    _, failures = metrics.compare(actual, limits)
    for failure in failures:
        print(*failure)
    print(f"{len(failures)} RR limits exceeded across {len(actual)} measurements")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
