"""Check a linear RGB render against the previous release and a reference.

Input files are H x W x 3 NumPy arrays in scene-linear RGB, top row first.
The optional crop is measured in the original frame so its boundary pixels
still have their real neighbors. Run with --help for arguments.
"""
import argparse
from pathlib import Path

import numpy as np


def luminance(path):
    rgb = np.load(path, allow_pickle=False)
    if rgb.ndim != 3 or rgb.shape[2] != 3 or not np.isfinite(rgb).all():
        raise ValueError(f"Expected finite RGB in {path}")
    return rgb @ np.array([0.2126, 0.7152, 0.0722])


def score(image, reference, region, threshold):
    if image.shape != reference.shape:
        raise ValueError("Image dimensions must match the reference")
    x, y, w, h = region
    if min(region) < 1 or x + w >= image.shape[1] or y + h >= image.shape[0]:
        raise ValueError("Leave a one-pixel border outside the measurement region")

    def crop(frame, dx=0, dy=0):
        return frame[y + dy:y + dy + h, x + dx:x + dx + w]

    neighbors = np.maximum.reduce([crop(image, dx, dy)
                                   for dx, dy in [(1, 0), (-1, 0), (0, 1), (0, -1)]])
    error = crop(image) - crop(reference)
    spikes = (error > threshold) & (crop(image) - neighbors > threshold)
    return int(spikes.sum()), float(np.abs(error).mean())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--region", type=int, nargs=4, metavar=("X", "Y", "W", "H"))
    parser.add_argument("--threshold", type=float, required=True, help="Linear luminance excess")
    args = parser.parse_args()
    if not np.isfinite(args.threshold) or args.threshold <= 0:
        parser.error("Use a finite positive threshold")
    ref = luminance(args.reference)
    h, w = ref.shape
    region = args.region or (1, 1, w - 2, h - 2)
    before, after = [score(luminance(path), ref, region, args.threshold)
                     for path in (args.baseline, args.candidate)]
    print(f"Isolated highlights {before[0]} -> {after[0]}, MAE {before[1]:.6f} -> {after[1]:.6f}")
    if after[0] > before[0] or after[1] > before[1]:
        raise SystemExit("Isolated highlights or luminance error increased")


if __name__ == "__main__":
    main()
