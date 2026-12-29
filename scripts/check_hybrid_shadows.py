"""Check the Bistro thin cast shadows on linear 1080p beauty captures.

The camera, time and lighting are fixed as documented in
docs/native/experiments/bistro-hybrid-shadows.md. Input is the 30 RGBA32F
frames after warm-up, with NRD diffuse/specular and native DLAA.
"""

import argparse
from pathlib import Path

import numpy as np


WIDTH, HEIGHT, FRAMES = 1920, 1080, 30
# The observed shadows are near the foreground sign. Preserve the pixel
# footprint of each region as well as reference units (linear luminance).
X0, X1, Y0, Y1 = 1346, 1548, 680, 900
Y, X = np.mgrid[Y0:Y1, X0:X1]


def rectangle(x0, x1, y0, y1):
    return (X >= x0) & (X < x1) & (Y >= y0) & (Y < y1)


def shadow_band(x0, x1, y, slope, half_width):
    return (
        (X >= x0) & (X < x1)
        & (abs(Y - y - (X - x0) * slope) <= half_width)
    )


def edge_metrics(rgb):
    """Report edge-step variation and the width of the color transition."""
    green = rgb[..., 1] / np.maximum(rgb.sum(axis=-1), 1e-5)
    columns = np.arange(1448, 1538)
    centers = 811 + (columns - columns[0]) * 0.285
    offsets = np.arange(-1, 9, 0.1)
    scanlines = []
    for sign in (-1, 1):
        profiles = np.stack([
            np.interp(y + sign * offsets, np.arange(Y0, Y1), green[:, x - X0])
            for x, y in zip(columns, centers, strict=True)
        ])
        trough = np.argmin(profiles[:, :34], axis=1)
        dark = profiles[np.arange(len(columns)), trough]
        lit = profiles[:, 63:].mean(axis=1)
        outward = np.arange(len(offsets))[None, :] >= trough[:, None]
        crossings = []
        for fraction in (0.2, 0.5, 0.8):
            index = (outward & (profiles >= (dark + fraction * (lit - dark))[:, None]))
            if not np.all(index.any(axis=1)):
                return float("inf"), 0., 0.
            crossings.append(offsets[np.argmax(index, axis=1)])
        width = crossings[2] - crossings[0]
        scanlines.append((
            np.std(np.diff(crossings[1][:54])),
            np.mean(width[:30]),
            np.mean(width[52:]),
        ))
    return np.mean(scanlines, axis=0)


def load_mean(path):
    files = sorted(path.glob("linear[0-9][0-9][0-9].f32"))
    if len(files) != FRAMES:
        raise ValueError(f"Expected {FRAMES} linear beauty frames in {path}, got {len(files)}")
    mean = np.zeros((Y1 - Y0, X1 - X0, 3), np.float64)
    for file in files:
        if file.stat().st_size != WIDTH * HEIGHT * 16:
            raise ValueError(f"Expected {WIDTH} x {HEIGHT} RGBA32F in {file}")
        frame = np.memmap(file, dtype="<f4", mode="r", shape=(HEIGHT, WIDTH, 4))
        region = frame[Y0:Y1, X0:X1, :3]
        if not np.all(np.isfinite(region)):
            raise ValueError(f"Nonfinite radiance in {file}")
        mean += region
    return mean / FRAMES


def check(path):
    rgb = load_mean(path)
    luminance = (rgb @ [0.2126, 0.7152, 0.0722]) * 10000
    regions = (
        ("post", rectangle(1354, 1362, 876, 899), rectangle(1370, 1390, 876, 899), 73, 0.20),
        ("front leg", shadow_band(1448, 1541, 811, 0.285, 1.6),
         shadow_band(1448, 1541, 821, 0.285, 1.6), 107, 0.31),
        ("wire", shadow_band(1448, 1528, 796.5, 0.178, 1),
         shadow_band(1448, 1528, 801.5, 0.178, 1), 174, 0.25),
        ("rear rail 1", rectangle(1399, 1407, 692, 698), rectangle(1399, 1407, 704, 711), 46, 0.13),
        ("rear rail 2", rectangle(1414, 1423, 731, 738), rectangle(1414, 1423, 718, 724), 79, 0.35),
    )
    passed = True
    for label, shadow, neighbor, min_neighbor, min_contrast in regions:
        dark, lit = luminance[shadow].mean(), luminance[neighbor].mean()
        contrast = (lit - dark) / max(lit, 1e-5)
        valid = lit >= min_neighbor and contrast >= min_contrast
        print(f"{path.name} {label} {dark:.1f}/{lit:.1f}, {contrast:.1%} {'PASS' if valid else 'FAIL'}")
        passed &= valid
    steps, near, far = edge_metrics(rgb)
    valid = steps < 0.23 and near > 1 and far - near > 0.2
    print(f"{path.name} edge variation {steps:.3f} px, "
          f"penumbra {near:.2f} to {far:.2f} px {'PASS' if valid else 'FAIL'}")
    return passed and valid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", nargs="+", type=Path)
    args = parser.parse_args()
    return 0 if all([check(path) for path in args.captures]) else 1


if __name__ == "__main__":
    raise SystemExit(main())
