"""Linear HDR measurements and the monotone RR quality gate. No Blender dependency."""
import csv
import math
from pathlib import Path
import tempfile

import numpy as np

import cases


KEY = ("backend", "spp", "case", "frame", "region")
LUMA = np.array([.2126, .7152, .0722], dtype=np.float32)
ERRORS = ("rgb_mae", "gradient_mae", "luma_p99", "delta_mae")
HEADER = KEY + ERRORS


def rectangles(name):
    return {"full": (0, 0, *cases.SIZE), **cases.REGIONS[name]}


def expected_keys(names, backends):
    return {(api, spp, name, frame, region)
            for api in backends for spp in cases.SAMPLES for name in names
            for frame in cases.POSES[name] for region in rectangles(name)}


def measure(actual, reference, regions, previous):
    """Adjacent signed gradients detect blur, false detail and displaced edges alike."""
    if actual.shape != reference.shape or actual.ndim != 3 or actual.shape[2] != 3:
        raise ValueError("Expected matching linear RGB images")
    error = actual - reference
    if not np.isfinite(error).all():
        raise ValueError("Non-finite pixel in RR or Cycles")
    y = error @ LUMA
    if previous is not None and previous.shape != y.shape:
        raise ValueError("Temporal reference size changed")
    scores = {}
    for region, (left, top, right, bottom) in regions.items():
        if not (0 <= left < right-1 < y.shape[1] and 0 <= top < bottom-1 < y.shape[0]):
            raise ValueError(f"Invalid rectangle {region}")
        roi = np.s_[top:bottom, left:right]
        v = y[roi]
        dx = np.abs(np.diff(v, axis=1))
        dy = np.abs(np.diff(v, axis=0))
        edge = (dx.sum(dtype=np.float64) + dy.sum(dtype=np.float64)) / (dx.size + dy.size)
        delta = None if previous is None else np.abs(v - previous[roi]).mean(dtype=np.float64)
        scores[region] = (np.abs(error[roi]).mean(dtype=np.float64), edge,
                          np.percentile(np.abs(v), 99), delta)
    return scores, y


def check_table(rows, expected):
    if rows.keys() != expected:
        missing = sorted(expected - rows.keys())
        extra = sorted(rows.keys() - expected)
        raise ValueError(f"Incomplete RR matrix. Missing {missing[:3]}, unexpected {extra[:3]}")
    for key, row in rows.items():
        first = key[3] == min(cases.POSES[key[2]])
        if len(row) != len(ERRORS) or (row[-1] is None) != first:
            raise ValueError(f"Missing or invalid temporal measurement at {key}")
        for value in (row[:-1] if first else row):
            if value is None or not math.isfinite(value) or value < 0:
                raise ValueError(f"Invalid error at {key}")


def read(path):
    rows = {}
    with path.open(encoding="utf-8", newline="") as f:
        source = csv.reader(f)
        if tuple(next(source, ())) != HEADER:
            raise ValueError("Wrong RR baseline header")
        for row in source:
            if len(row) != len(HEADER):
                raise ValueError("Wrong RR field count")
            api, spp, name, frame, region, *values = row
            key = (api, int(spp), name, int(frame), region)
            if key in rows:
                raise ValueError(f"Duplicate RR limit {key}")
            rows[key] = tuple(float(v) if v else None for v in values)
    return rows


def write(path, rows):
    with path.open("x", encoding="utf-8", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(HEADER)
        for key, row in sorted(rows.items()):
            out.writerow((*key, *("" if v is None else f"{v:.6f}" for v in row)))


def compare(rows, limits):
    """Never let another SPP, backend, region, frame or metric conceal a loss."""
    best = limits.copy()
    failures = []
    for key, measured in sorted(rows.items()):
        record = list(limits[key])
        for i, value in enumerate(measured):
            if value is None:
                continue
            value = float(f"{value:.6f}")
            if value > record[i]:
                failures.append((*key, ERRORS[i], value, record[i]))
            else:
                record[i] = value
        best[key] = tuple(record)
    return best, failures


def tighten(path, previous, best):
    if previous == best:
        return
    if best.keys() != previous.keys() or compare(best, previous)[1]:
        raise ValueError("Cannot relax or remove an RR limit")
    with tempfile.TemporaryDirectory(dir=path.parent) as folder:
        tmp = Path(folder) / path.name
        write(tmp, best)
        if previous != read(path):
            raise RuntimeError("RR limits changed during this run. Rerun before updating.")
        tmp.replace(path)
