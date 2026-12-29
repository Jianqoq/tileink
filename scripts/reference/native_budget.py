"""Display conversion and GPU timing helpers for backend diagnostics."""
import csv

import numpy as np


def display(rgb):
    """Match ray_output.hlsl at EV 0 before RGBA8 quantization."""
    x = np.clip(rgb, 0, 65504)
    x = np.clip((x * (2.51*x + .03)) / (x * (2.43*x + .59) + .14), 0, 1)
    return np.where(x < .0031308, 12.92*x, 1.055*x**(1/2.4) - .055)


def frame_metrics(path, count):
    """Report startup and interruptions separately. Keep every measured frame."""
    if not path.exists():
        # Comparisons against older binaries lack a timeline.
        return dict.fromkeys(('first_wall_ms', 'startup_ms', 'max_gap_ms', 'max_gpu_ms', 'over_1_5x'))
    with path.open(newline='') as f:
        rows = list(csv.DictReader(f))
    measured = [r for r in rows if r['phase'] == 'measure']
    if (count <= 0 or len(measured) != count or measured != rows[12:12+count]
            or any(r['phase'] != 'prefix' for r in rows[:12])
            or any(r['phase'] != 'capture' for r in rows[12+count:])
            or [int(r['frame']) for r in rows[:12+count]] != list(range(12+count))):
        raise ValueError(f'missing or interrupted frame sequence in {path}')
    gpu = np.array([float(r['gpu_ms']) for r in measured])
    starts = np.array([float(r['start_ms']) for r in measured])
    wall = np.array([float(r['wall_ms']) for r in measured])
    if (not np.isfinite([gpu, starts, wall]).all() or np.any(gpu <= 0)
            or np.any(wall <= 0) or np.any(np.diff(starts) < wall[:-1] - 1e-5)):
        raise ValueError(f'invalid frame times in {path}')
    # Match the nearest-rank P50 emitted by reference_trace, including even N.
    p50 = np.sort(gpu)[(count - 1) // 2]
    return dict(first_wall_ms=float(rows[0]['wall_ms']), startup_ms=starts[0],
                max_gap_ms=round(max(0., np.max(np.diff(starts)-wall[:-1], initial=0.)), 6),
                max_gpu_ms=gpu.max(), over_1_5x=np.count_nonzero(gpu > 1.5*p50))
