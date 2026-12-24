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


def run(scene, api, fx, binary, source, work, frames, capture, fixed_spp=None):
    env = {k: v for k, v in os.environ.items() if not k.startswith("TRACE_")}
    env.update(TRACE_SCHEDULE="local", TRACE_FRAMES=str(frames), TRACE_MODE="hybrid",
               TRACE_ROULETTE="0", TRACE_DIRECT="deferred", TRACE_MOTION="full",
               TRACE_MOVE_PREFIX="" if scene == "atrium" else "Asset ", TRACE_SPP="1",
               TRACE_TIMINGS_ONLY="1", TRACE_FX=fx)
    if capture:
        env["TRACE_LINEAR"] = "1"
    if fixed_spp:
        # A single static sweep shares the warmup and reference pose across
        # budgets. The worker captures the last frame outside its timer.
        env.update(TRACE_SWEEP=str(fixed_spp), TRACE_MOTION="fixed")
    proc = subprocess.run([binary / (api + ".exe"), source, "live", work],
                          env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if proc.returncode or b"Local" not in proc.stdout:
        raise RuntimeError(proc.stdout.decode(errors="replace")[-1500:])
    if fixed_spp:
        work = work / str(fixed_spp)
    prefix = f"{api}-{fixed_spp or 1}"
    timeline = read(work / f"{prefix}-frames.csv")
    data = [row for row in timeline if row["phase"] == "measure"]
    assert len(data) == frames and sum(r["phase"] == "prefix" for r in timeline) == (1 if fixed_spp else 12)
    wall, gpu = [np.array([float(r[k]) for r in data]) for k in ("wall_ms", "gpu_ms")]
    peak = int(read(work / f"{api}.csv")[0]["peak_bytes"]) / 2**20
    stages = []
    if capture:
        stages = (work / f"{prefix}-initial.txt").read_text().splitlines()
        assert stages.count("RTXPT Ray Reconstruction") == int(fx != "off"), stages
    return dict(frames=frames, wall=np.median(wall), gpu=np.median(gpu),
                wall99=np.quantile(wall, .99, method="inverted_cdf"),
                gpu99=np.quantile(gpu, .99, method="inverted_cdf"),
                wall_max=wall.max(), slow=int((wall > 1.5 * np.median(wall)).sum()),
                fps=1000 / wall.mean(), peak_mib=peak, stages="|".join(stages)), timeline


def compare(paths, api, source, height, phase, fixed_spp=None):
    def load(file):
        image = np.fromfile(file, dtype="<f4").reshape(height, height * 16 // 9, 3)
        if not np.isfinite(image).all():
            raise ValueError(f"Invalid image {file}")
        return image

    if fixed_spp:
        paths = [d / str(fixed_spp) for d in paths]
    a, b = [load(d / f"{api}-{fixed_spp or 1}-{phase}.rgb") for d in paths]
    diff = np.subtract(a, b, dtype=np.float64)
    row = dict(phase=phase, before=hashlib.sha256(a).hexdigest(),
               after=hashlib.sha256(b).hexdigest(),
               pixels=int(np.any(diff != 0, axis=2).sum()), max_abs=np.abs(diff).max(),
               pair_rmse=np.sqrt(np.mean(diff ** 2)), base_cycles="", after_cycles="")
    if fixed_spp or phase == 0:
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
                        choices=["off", "rr"])
    parser.add_argument("--frames", type=int, default=240)
    parser.add_argument("--fixed-spp", type=int,
                        help="Use a static camera and capture the last frame at this SPP")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--timing-only", action="store_true")
    parser.add_argument("--filtered-deferred", action="store_true",
                        help="Require a filtered Integrated baseline and raster Deferred candidate")
    args = parser.parse_args()
    if args.fixed_spp is not None and not 1 <= args.fixed_spp <= 65536:
        parser.error("--fixed-spp must be in 1..65536")
    if args.frames < (1 if args.fixed_spp else 120) or args.repeat < 1:
        parser.error("Use at least one frame (120 for motion) and one pair")
    if args.timing_only and (args.filtered_deferred or args.fixed_spp):
        parser.error("Stage validation and static sweeps require capture")
    out = args.output
    out.mkdir(parents=True, exist_ok=False)
    rows, captures = [], []
    cases = list(itertools.product(args.heights, args.scenes, args.backends, args.filters))
    for trial, (i, (h, scene, api, fx)) in itertools.product(range(args.repeat), enumerate(cases)):
        meta = dict(scene=scene, height=h, api=api, filter=fx, trial=trial)
        if args.fixed_spp:
            meta["fixed_spp"] = args.fixed_spp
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
                                    args.frames, not args.timing_only, args.fixed_spp)
                name = paths[idx].name
                pair[idx] = dict(meta, build=name, order=order + 1, **result)
                write(out / f"{tag}-{name}.csv", times)
            if args.filtered_deferred and fx != "off" and not args.timing_only:
                old = pair[0]["stages"].split("|")
                new = pair[1]["stages"].split("|")
                assert "Ray transport" in old and "Hybrid lighting" not in old, old
                assert new[:2] == ["Raster visibility", "G-buffer resolve"], new
                assert new[-2:] == ["RTXPT Ray Reconstruction", "Ray display"], new
                assert new[2:-2] and set(new[2:-2]) == {"Hybrid lighting"}, new
            else:
                assert pair[0]["stages"] == pair[1]["stages"]
            rows.extend([pair[0], pair[1]])
            if not args.timing_only:
                phases = [args.frames - 1] if args.fixed_spp else [0, 30, 60, 90]
                for phase in phases:
                    captures.append(dict(meta, **compare(paths, api, source, h, phase, args.fixed_spp)))
                write(out / "quality.csv", captures)
                if fx == "off" and any(r["before"] != r["after"] for r in captures[-len(phases):]):
                    raise ValueError(f"Changed unfiltered output for {tag}")
            write(out / "times.csv", rows)
            print(tag, *[round(pair[j]["fps"], 2) for j in (0, 1)], flush=True)


if __name__ == "__main__":
    main()
