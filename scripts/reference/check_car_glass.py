"""Check the reflected wall joint in linear 1080p CarConcept camera 0 frames.

Run python check_car_glass.py CYCLES.rgb TILEINK_RAW.npy RR.npy [RR.npy ...]
with matched poses. RAW must be an independent high-sample reference.
"""
import argparse
from pathlib import Path

import numpy as np


def region(path):
    if path.suffix == '.rgb':
        frame = np.fromfile(path, dtype='<f4').reshape(1080, 1920, 3)
    else:
        frame = np.load(path, allow_pickle=False)
    if frame.shape != (1080, 1920, 3) or not np.isfinite(frame).all():
        raise ValueError(f'Expected a finite 1080p linear RGB frame in {path}')
    return frame[526:622, 1180:1300] @ np.array([.2126, .7152, .0722])


def joint_track(reference):
    # Locate the curved trough on references only. A blurred candidate
    # must not pass by measuring a different dark feature in each row.
    rows = np.arange(len(reference))
    smooth = np.lib.stride_tricks.sliding_window_view(reference, 5, axis=1).mean(-1)
    x = smooth.argmin(1) + 2
    residual = x - np.polyval(np.polyfit(rows, x, 2), rows)
    keep = np.abs(residual) < 6
    if keep.sum() < len(rows) / 2:
        raise ValueError('No consistent reflected joint in the reference frames')
    center = np.rint(np.polyval(np.polyfit(rows[keep], x[keep], 2), rows)).astype(int)
    if center.min() < 16 or center.max() >= reference.shape[1] - 16:
        raise ValueError('Wrong camera or crop for the reflected joint')
    return center


def contrast(image, center):
    offsets = np.arange(-16, 17)
    values = image[np.arange(len(center))[:, None], center[:, None] + offsets]
    flank = values[:, np.abs(offsets) >= 10].mean()
    if flank <= 0:
        raise ValueError('No illumination next to the reflected joint')
    return 1 - values[:, np.abs(offsets) <= 1].mean() / flank


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('cycles', type=Path)
    parser.add_argument('raw', type=Path)
    parser.add_argument('frames', type=Path, nargs='+')
    args = parser.parse_args()
    refs = [region(args.cycles), region(args.raw)]
    center = joint_track(np.mean(refs, axis=0))
    a, b = [contrast(image, center) for image in refs]
    print(f'Cycles {a:.2%}, RAW {b:.2%}')
    if min(a, b) < .3 or abs(a - b) > .1:
        raise SystemExit('References lack a matching high-contrast reflection')
    for path in args.frames:
        measured = contrast(region(path), center)
        print(f'{path.name} {measured:.2%}')
        if not min(a, b) - .1 <= measured <= max(a, b) + .1:
            raise SystemExit('The reflected joint is missing or overemphasized')


if __name__ == '__main__':
    main()
