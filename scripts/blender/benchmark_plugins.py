"""Compare two release builds of reference_trace against Blender exports.

Each binary directory contains dx12.exe and vulkan.exe. Capture uses a separate
motion replay. Keep summaries and frame times, discard raw frames after scoring.
"""
import argparse
import csv
import hashlib
import itertools
import json
import os
from pathlib import Path
import subprocess
import tempfile

import numpy as np


def read(file):
    with file.open(newline="") as stream:
        return list(csv.DictReader(stream))


def write(file, rows):
    with file.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def run(scene, api, fx, binary, source, work, frames, capture):
    env = {k: v for k, v in os.environ.items() if not k.startswith("TRACE_")}
    env.update(TRACE_SCHEDULE="local", TRACE_FRAMES=str(frames), TRACE_MODE="hybrid",
               TRACE_ROULETTE="0", TRACE_DIRECT="deferred", TRACE_MOTION="full",
               TRACE_MOVE_PREFIX="" if scene == "atrium" else "Asset ", TRACE_SPP="1",
               TRACE_TIMINGS_ONLY="1", TRACE_FX=fx)
    if capture:
        env["TRACE_LINEAR"] = "1"
    proc = subprocess.run([binary / (api + ".exe"), source, "live", work],
                          env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if proc.returncode or b"Local" not in proc.stdout:
        raise RuntimeError(proc.stdout.decode(errors="replace")[-1500:])
    timeline = read(work / f"{api}-1-frames.csv")
    data = [row for row in timeline if row["phase"] == "measure"]
    assert len(data) == frames and sum(r["phase"] == "prefix" for r in timeline) == 12
    wall, gpu = [np.array([float(r[k]) for r in data]) for k in ("wall_ms", "gpu_ms")]
    peak = int(read(work / f"{api}.csv")[0]["peak_bytes"]) / 2**20
    stages = []
    if capture:
        stages = (work / f"{api}-1-initial.txt").read_text().splitlines()
        assert stages.count("Ray filter") == int(fx != "off"), stages
    return dict(frames=frames, wall=np.median(wall), gpu=np.median(gpu),
                wall99=np.quantile(wall, .99, method="inverted_cdf"),
                gpu99=np.quantile(gpu, .99, method="inverted_cdf"),
                wall_max=wall.max(), slow=int((wall > 1.5 * np.median(wall)).sum()),
                fps=1000 / wall.mean(), peak_mib=peak, stages="|".join(stages)), timeline


def compare(paths, api, source, height, phase):
    def load(file):
        image = np.fromfile(file, dtype="<f4").reshape(height, height * 16 // 9, 3)
        if not np.isfinite(image).all():
            raise ValueError(f"Invalid image {file}")
        return image

    a, b = [load(d / f"{api}-1-{phase}.rgb") for d in paths]
    diff = np.subtract(a, b, dtype=np.float64)
    row = dict(phase=phase, before=hashlib.sha256(a).hexdigest(),
               after=hashlib.sha256(b).hexdigest(),
               pixels=int(np.any(diff != 0, axis=2).sum()), max_abs=np.abs(diff).max(),
               pair_rmse=np.sqrt(np.mean(diff ** 2)), base_cycles="", after_cycles="")
    if phase == 0:
        ref = load(source / "cycles-0.rgb")
        for key, image in (("base_cycles", a), ("after_cycles", b)):
            row[key] = np.sqrt(np.mean(np.subtract(image, ref, dtype=np.float64) ** 2))
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("before", "after", "output"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--library", type=Path, default=Path("artifacts/native-hdri/library"))
    parser.add_argument("--scenes", nargs="+", default=["watch", "atrium", "car", "lounge"])
    parser.add_argument("--heights", nargs="+", type=int, default=[1080, 1440, 2160])
    parser.add_argument("--backends", nargs="+", default=["dx12", "vulkan"])
    parser.add_argument("--filters", nargs="+", default=["off"],
                        choices=["off", "reblur", "relax", "rr"])
    parser.add_argument("--frames", type=int, default=240)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--timing-only", action="store_true")
    args = parser.parse_args()
    if args.frames < 120 or args.repeat < 1:
        parser.error("Use at least one 120-frame motion cycle and one pair")
    out = args.output
    out.mkdir(parents=True, exist_ok=False)
    rows, captures = [], []
    cases = list(itertools.product(args.heights, args.scenes, args.backends, args.filters))
    for trial, (i, (h, scene, api, fx)) in itertools.product(range(args.repeat), enumerate(cases)):
        meta = dict(scene=scene, height=h, api=api, filter=fx, trial=trial)
        source = args.library / f"{scene}-{h}"
        info = json.loads((source / "scene.json").read_text())
        assert (info["width"], info["height"], info["samples"], info["bounces"]) == (h * 16 // 9, h, 512, 6)
        tag = f"{scene}-{h}-{api}-{fx}-{trial}"
        with tempfile.TemporaryDirectory(dir=out) as tmp:
            pair = {}
            paths = [Path(tmp, "base"), Path(tmp, "after")]
            reverse = (i + trial) % 2
            for order, idx in enumerate((reverse, 1 - reverse)):
                binary = (args.before, args.after)[idx]
                result, times = run(scene, api, fx, binary, source, paths[idx],
                                    args.frames, not args.timing_only)
                name = paths[idx].name
                pair[idx] = dict(meta, build=name, order=order + 1, **result)
                write(out / f"{tag}-{name}.csv", times)
            assert pair[0]["stages"] == pair[1]["stages"]
            rows.extend([pair[0], pair[1]])
            if not args.timing_only:
                for phase in (0, 30, 60, 90):
                    captures.append(dict(meta, **compare(paths, api, source, h, phase)))
                write(out / "quality.csv", captures)
                if fx == "off" and any(r["before"] != r["after"] for r in captures[-4:]):
                    raise ValueError(f"Changed unfiltered output for {tag}")
            write(out / "times.csv", rows)
            print(tag, *[round(pair[j]["fps"], 2) for j in (0, 1)], flush=True)


if __name__ == "__main__":
    main()
