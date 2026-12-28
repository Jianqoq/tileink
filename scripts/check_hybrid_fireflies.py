"""Bistro static-camera regression. See docs/native/experiments/bistro-hybrid-transport.md.

Run on the 30 linear RGBA32F beauty readbacks after 30 warm-up frames.
Check isolated peaks and wide chromatic blotches separately. A uniform
exposure change cannot improve the chromaticity test.
"""

import argparse
from pathlib import Path

import numpy as np


REGIONS = {
    "paving": (922, 918, 1886, 1061),
    "door": (778, 652, 853, 726),
}


def peak_ratio(luma):
    """Compare against both the same pixel over time and the surrounding surface."""
    center = luma[:, 4:-4, 4:-4]
    _, h, w = center.shape
    ring = sum(
        luma[:, y:y+h, x:x+w]
        for y in (0, 4, 8)
        for x in (0, 4, 8)
        if (y, x) != (4, 4)
    ) / 8
    background = np.maximum(ring, np.median(center, axis=0))
    return np.percentile(center / np.maximum(background, 1e-8), 99.99)


def check_arch(name, frames):
    # Include the narrow ribs as well as the ceiling. A mask limited to the
    # broadest surface hid most of the remaining colored outliers.
    rgb = np.stack([frame[306:356, 1490:1548, :3] for frame in frames])
    total = rgb.sum(axis=-1, keepdims=True)
    if not np.isfinite(rgb).all() or np.any(total <= 0):
        raise ValueError(f"{name} invalid arch pixels")
    chroma = rgb / total
    drift = np.ptp(chroma - np.median(chroma, axis=0), axis=-1)
    tail = np.percentile(drift, 99)
    unstable = np.mean(drift > 0.05)
    # Check both sides of an arch rib and the blue bulb above the stone.
    # Desaturating the light or flattening the rib must not pass.
    y = rgb @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    ridge = y[:, 29:33, 12:46].mean()
    seam = y[:, 26:28, 12:46].mean()
    bulb = np.stack([frame[294:301, 1514:1523, :3] for frame in frames])
    red, green, blue = bulb.mean(axis=(0, 1, 2))
    ok = (
        tail <= 0.07 and unstable <= 0.025
        and ridge >= 1.5 * seam > 0
        and blue > 1.5 * green > 3 * red > 0
        and blue > 5 * ridge
    )
    print(
        f"{name} arch chroma p99 {100 * tail:.3f} pp, "
        f">5 pp {100 * unstable:.3f}%, rib {ridge / seam:.2f}x, "
        f"bulb B/G {blue / green:.2f}x {'PASS' if ok else 'FAIL'}"
    )
    return bool(ok)


def check(path):
    frames = []
    for index in range(30, 60):
        file = path / f"linear{index:03d}.f32"
        if file.stat().st_size != 1080 * 1920 * 16:
            raise ValueError(f"Expected 1920x1080 RGBA32F at {file}")
        frames.append(np.memmap(file, "<f4", "r", shape=(1080, 1920, 4)))
    passed = check_arch(path.name, frames)
    for name, (x0, y0, x1, y1) in REGIONS.items():
        rgb = np.stack([frame[y0:y1, x0:x1, :3] for frame in frames])
        luma = rgb @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        if not np.isfinite(luma).all() or np.any(luma.mean(axis=(1, 2)) <= 0):
            raise ValueError(f"{name} contains non-finite values or blank frames")
        ratio = peak_ratio(luma)
        # Fewer than one in 10,000 pixels may exceed both baselines by 1.5 stops.
        ok = ratio <= 2**1.5
        print(f"{path.name} {name} p99.99 {ratio:.3f}x {'PASS' if ok else 'FAIL'}")
        passed &= bool(ok)
    return passed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("readbacks", type=Path, nargs="+")
    results = [check(path) for path in parser.parse_args().readbacks]
    raise SystemExit(0 if all(results) else 1)
