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


def check_mirror_door(name, frames, reference, hit_info):
    # Restrict the comparison to the door reflected behind the MENU sign.
    crop = np.s_[665:687, 1300:1350]
    shape = (1080, 1920, 4)
    reference = np.memmap(reference, "<f4", "r", shape=shape)[crop][..., :3]
    hits = np.memmap(hit_info, "<f4", "r", shape=shape)[crop]
    mask = hits[..., 1] == 2932
    valid = (mask[1:-1, 1:-1] & mask[:-2, 1:-1] & mask[2:, 1:-1]
             & mask[1:-1, :-2] & mask[1:-1, 2:])
    if mask.sum() != 1093 or not valid.any():
        raise ValueError("Unexpected Bistro Outside mirror or camera")

    def display(rgb):
        def curve(x):
            return x * (.22 * (29 / 30) * x + .02) / (x * (.22 * x + .3) + .06)
        color = np.clip(curve(np.clip(rgb, 0, 65504) * 37.744174) / curve(5.1), 0, 1)
        return np.where(color <= .0031308, 12.92 * color,
                        1.055 * color**(1 / 2.4) - .055) * 255

    weights = np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    samples = np.stack([frame[crop][..., :3] for frame in frames])
    delta = display(samples.mean(axis=0)) - display(reference)
    error = np.abs(delta[mask]).mean()
    residual = delta @ weights
    high = residual[1:-1, 1:-1] - 0.25 * (
        residual[:-2, 1:-1] + residual[2:, 1:-1]
        + residual[1:-1, :-2] + residual[1:-1, 2:]
    )
    fine_error = np.sqrt(np.square(high[valid]).mean())
    temporal = np.abs(np.diff(display(samples[:, mask]) @ weights, axis=0)).mean()
    # Keep an absolute limit too, so flattening or darkening the receiver
    # cannot pass by reducing variation alone.
    ok = fine_error <= 6.8 and temporal <= 0.22 and error <= 20.1
    print(f"{name} mirror door fine RMS {fine_error:.3f}, "
          f"frame delta {temporal:.3f}, RGB MAE {error:.3f} {'PASS' if ok else 'FAIL'}")
    return bool(ok)


def check(path, mirror=None):
    frames = []
    for index in range(30, 60):
        file = path / f"linear{index:03d}.f32"
        if file.stat().st_size != 1080 * 1920 * 16:
            raise ValueError(f"Expected 1920x1080 RGBA32F at {file}")
        frames.append(np.memmap(file, "<f4", "r", shape=(1080, 1920, 4)))
    passed = check_arch(path.name, frames)
    if mirror:
        passed &= check_mirror_door(path.name, frames, *mirror)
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
    parser.add_argument(
        "--mirror-door", nargs=2, type=Path, metavar=("CYCLES_RGBA", "HIT_INFO_RGBA"),
        help="also check the reflected door against the corrected local Bistro reference",
    )
    args = parser.parse_args()
    results = [check(path, args.mirror_door) for path in args.readbacks]
    raise SystemExit(0 if all(results) else 1)
