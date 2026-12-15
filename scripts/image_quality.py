"""Compare deterministic RGBA8 replays to a spatially supersampled reference.

Each prefix supplies .rgba (one frame), .raw (motion) and one or more
.jsonl timing logs. The last JSON record in each log owns the measured run.
The reference may also be a lossless baseline for a parity check. Flow is
estimated on the reference alone so a blurred candidate cannot improve its
score by changing the motion estimator. Values use 8-bit display levels.
"""
import argparse
import json
import math
from pathlib import Path
from statistics import median

import numpy as np


def region(movie, rect):
    x, y, w, h = rect
    if min(x, y) < 0 or min(w, h) < 12 or x+w > movie.shape[2] or y+h > movie.shape[1]:
        raise ValueError(f"invalid crop {rect} for {movie.shape}")
    return movie[:, y:y+h, x:x+w]


def luminance(rgb):
    return (rgb[..., 0]*np.float32(0.2126) + rgb[..., 1]*np.float32(0.7152)
            + rgb[..., 2]*np.float32(0.0722))


def gradients(y):
    return np.hypot(y[1:, 1:]-y[:-1, 1:], y[1:, 1:]-y[1:, :-1])


def blocks(previous, current):
    # Track 8x8 blocks using a three-step search. Edge padding ensures
    # partial blocks and narrow diagnostic regions can be evaluated too.
    h, w = current.shape
    y, x = np.mgrid[4:h:8, 4:w:8]
    origin_y, origin_x = y.copy(), x.copy()
    rows, cols = np.mgrid[-3:4:2, -3:4:2]
    def taps(frame, y, x):
        return frame[(y[..., None]+rows.ravel()).clip(0, h-1),
                     (x[..., None]+cols.ravel()).clip(0, w-1)]
    target = taps(current, y, x)
    for step in (4, 2, 1):
        best = np.abs(target-taps(previous, y, x)).mean(-1)
        next_y, next_x = y.copy(), x.copy()
        for dy, dx in [(0,-1),(0,1),(-1,0),(1,0),(-1,-1),(1,1),(-1,1),(1,-1)]:
            yy, xx = y+dy*step, x+dx*step
            error = np.abs(target-taps(previous, yy, xx)).mean(-1)
            improve = error < best
            next_y[improve], next_x[improve] = yy[improve], xx[improve]
            best = np.minimum(error, best)
        y, x = next_y, next_x
    def expand(delta):
        return delta[np.minimum(np.arange(h)//8, delta.shape[0]-1)[:, None],
                     np.minimum(np.arange(w)//8, delta.shape[1]-1)]
    return ((np.arange(h)[:, None]+expand(y-origin_y)).clip(0, h-1),
            (np.arange(w)+expand(x-origin_x)).clip(0, w-1))


def assess(movie, reference):
    if movie.shape != reference.shape or len(movie) < 3 or min(movie.shape[1:3]) < 12:
        raise ValueError("need matching captures and at least three motion frames")
    motion, flicker, ghost, grad, edges = [], [], [], [], []
    prev_ref = prev_error = prev_delta = None
    for frame, truth in zip(movie, reference):
        y, target = luminance(frame), luminance(truth)
        error = y-target
        strength, expected = gradients(y), gradients(target)
        edge = expected > 20
        grad.append(float(strength[edge].sum()/max(1., expected[edge].sum())))
        edges.append(float((strength[edge] < 0.35*expected[edge]).sum()/max(1, edge.sum())))
        if prev_ref is not None:
            warp = blocks(prev_ref, target)
            delta = error-prev_error[warp]
            motion.append(float(np.abs(delta).mean()))
            if prev_delta is not None:
                flicker.append(float(np.abs(delta-prev_delta[warp]).mean()))
            # An error pointing toward a departed high-contrast feature
            # estimates trailing color. Report zero on a stationary frame.
            departing = prev_ref-target
            moving = np.abs(departing) > 20
            trail = np.maximum(0., error*np.sign(departing))
            ghost.append(float(trail[moving].sum()/max(1, moving.sum())))
            prev_delta = delta
        prev_ref, prev_error = target, error
    d = np.abs(movie[0, ..., :3].astype(np.int16)-reference[0, ..., :3])
    return dict(mae=float(d.mean()), maximum=int(d.max()), changed=int((d.max(-1)>=3).sum()),
                sharpness=float(np.mean(grad)), missing_edges=float(np.mean(edges)),
                motion=float(np.mean(motion)), flicker=float(np.mean(flicker)), ghost=float(np.mean(ghost)))


def perf(samples):
    result = {}
    for key, field, unit in [('fps', 'wall', 1), ('gpu_ms', 'gpu', 1), ('vram_mib', 'vram', 2**20)]:
        values = [s.get(field) for s in samples]
        if not values or any(v is None or not math.isfinite(v) or v <= 0 for v in values):
            raise ValueError(f"missing or invalid {field} timing sample")
        result[key] = median(values)/unit
    return result


def failures(current, baseline, limits):
    # Negative tolerances are floors (e.g. -0.05 permits a 5% FPS loss).
    bad = []
    for key, allowance in limits.items():
        if key not in current or key not in baseline or not math.isfinite(allowance):
            raise ValueError(f"unknown or invalid threshold {key}")
        bound = baseline[key]*(1+allowance)
        if (current[key] < bound if allowance < 0 else current[key] > bound):
            bad.append(dict(metric=key, actual=current[key], bound=bound))
    return bad


def timing(path):
    records = [json.loads(s) for s in Path(path).read_text(encoding="utf-8-sig").splitlines()
               if s.strip().startswith("{")]
    if not records:
        raise ValueError(f"missing measurements in {path}")
    return records[-1]


def capture(prefix, ext, shape):
    path = Path(prefix+ext)
    if path.stat().st_size != math.prod(shape):
        raise ValueError(f"invalid byte count for {path}, expected {math.prod(shape)}")
    return np.memmap(path, dtype="uint8", mode="r", shape=shape)


def evaluate(desc, size, regions, reference):
    path = desc["prefix"]
    result = perf([timing(p) for p in desc.get("runs", [path+".jsonl"])])
    width, height, count = size
    movie = capture(path, ".raw", (count, height, width, 4))
    still = capture(path, ".rgba", (1, height, width, 4))
    for name, rect in regions.items():
        metrics = assess(region(movie, rect), region(reference[0], rect))
        image = region(still, rect)[0, ..., :3]
        truth = region(reference[1], rect)[0, ..., :3]
        delta = np.abs(image.astype(np.int16)-truth)
        metrics.update(mae=float(delta.mean()), maximum=int(delta.max()),
                       changed=int((delta.max(-1)>=3).sum()))
        result.update({name+"."+k: v for k, v in metrics.items()})
    return result


def run(config):
    width, height, count = config["size"]
    ref = config["reference"]
    reference = (capture(ref, ".raw", (count, height, width, 4)),
                 capture(ref, ".rgba", (1, height, width, 4)))
    regions = config.get("regions", {"full": [0, 0, width, height]})
    if not regions:
        raise ValueError("need at least one comparison region")
    before, after = [evaluate(config[k], config["size"], regions, reference)
                     for k in ["before", "after"]]
    return dict(before=before, after=after, failed=failures(after, before, config["limits"]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("configuration", type=Path)
    args = parser.parse_args()
    report = run(json.loads(args.configuration.read_text(encoding="utf-8-sig")))
    print(json.dumps(report, indent=2, allow_nan=False))
    raise SystemExit(int(bool(report["failed"])))
