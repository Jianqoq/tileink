"""Paired live Path tests at native resolution, constant camera SPP and lighting."""
import argparse
import csv
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np

from compare import frames, metric
from benchmark import run


from native_scenes import SCENES, SIZES
from native_sweep import reference
from viewport_sweep import pan_input


def measure(binary, source, dst, api, spp, count, **controls):
    run(binary, source, 'live', dst, TRACE_MODE='path',
        TRACE_LINEAR='1', TRACE_SPP=str(spp), TRACE_FRAMES=str(count), **controls)
    with (dst/f'{api}.csv').open(newline='') as f:
        [row] = csv.DictReader(f)
    with (dst/f'{api}-{spp}-passes.csv').open(newline='') as f:
        passes = {r['pass']: float(r['mean_ms']) for r in csv.DictReader(f)}
    if int(row['frames']) != count or int(row['spp']) != spp or passes['Ray transport'] <= 0:
        raise ValueError(f'unexpected submission sequence {passes}')
    return dict(**row, visibility_ms=passes.get('Primary visibility', 0),
                transport_ms=passes['Ray transport'], display_ms=passes['Ray display'])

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


def compare(library, baseline, current, output, scenes, heights, count, depths, paired=False):
    writer = None
    with output.open('x', newline='') as out:
        for i, name in enumerate(scenes):
            signature = None
            for j, height in enumerate(heights):
                scene = library/f'{name}-{height}'
                inputs = reference(scene, height)
                if signature is not None and signature != inputs:
                    raise ValueError(f'changed model, camera or light in {scene}')
                signature = inputs
                meta = json.loads((scene/'scene.json').read_text())
                ref = frames(scene, meta, 'cycles')
                screen = display(ref)
                with TemporaryDirectory(dir=output.parent) as scratch:
                    src = pan_input(scene, meta, Path(scratch))
                    path = src/'scene.json'
                    pan = json.loads(path.read_text())
                    for k, depth in enumerate(depths):
                        path.write_text(json.dumps(dict(pan, bounces=depth)))
                        for a, api in enumerate(('dx12', 'vulkan')):
                            configs = [('before', baseline), ('full', current), ('roulette', current)]
                            if paired:
                                # Pair identical path decisions in both executables.
                                configs.append(('before-roulette', baseline))
                            if (i+j+k+a) % 2:
                                configs.reverse()
                            rows, shots = {}, {}
                            for order, (mode, build) in enumerate(configs):
                                dest = src/mode
                                timing = measure(build/f'{api}.exe', src, dest, api, 1,
                                                 count, TRACE_ROULETTE=str(int(mode.endswith('roulette'))))
                                if paired:
                                    timing.update(frame_metrics(dest/f'{api}-1-frames.csv', count))
                                pixels = frames(dest, pan, f'{api}-1')
                                if not np.isfinite(pixels).all():
                                    raise ValueError('non-finite radiance')
                                shots[mode] = pixels
                                error = metric(ref, pixels[:1])
                                residual = np.abs(display(pixels[:1])-screen)
                                rows[mode] = dict(scene=name, height=height, width=meta['width'],
                                                  cycles_spp=meta['samples'], api=api, bounces=depth,
                                                  mode=mode, order=order, **timing, rmse=error['rmse'],
                                                  mae=error['mae'], energy=error['energy_ratio'],
                                                  display_mae=residual.mean(dtype=np.float64),
                                                  display_p99=np.quantile(residual, .99))
                            if depth >= 2 and np.array_equal(shots['full'], shots['roulette']):
                                raise ValueError(f'no roulette effect in {scene} on {api}')
                            for mode, row in rows.items():
                                # Only A has a Cycles reference. Compare B against the matched
                                # pre-change capture at B, never against A.
                                before = 'before-roulette' if paired and mode.endswith('roulette') else 'before'
                                delta = shots[mode]-shots[before]
                                rms = np.sqrt(np.mean(delta*delta, axis=(1, 2, 3), dtype=np.float64))
                                row.update(delta_a=rms[0], delta_b=rms[1])
                                if paired:
                                    row.update(changed_a=np.count_nonzero(np.any(delta[0] != 0, axis=-1)),
                                               changed_b=np.count_nonzero(np.any(delta[1] != 0, axis=-1)))
                                if writer is None:
                                    writer = csv.DictWriter(out, row.keys(), lineterminator='\n')
                                    writer.writeheader()
                                writer.writerow(row)
                            out.flush()
                            print(scene.name, api, depth, {m: r['fps'] for m, r in rows.items()},
                                  flush=True)


def confirm(library, current, output, scenes, heights, count, profiles, repeats):
    """Repeat selected profiles, measuring bright pixels independently of the background."""
    writer = None
    with output.open('x', newline='') as out:
        for i, name in enumerate(scenes):
            for j, height in enumerate(heights):
                scene = library/f'{name}-{height}'
                reference(scene, height)
                meta = json.loads((scene/'scene.json').read_text())
                ref = frames(scene, meta, 'cycles')
                screen = display(ref)
                y = ref @ np.array([.2126, .7152, .0722], dtype=np.float32)
                bright = y >= np.quantile(y, .95)
                with TemporaryDirectory(dir=output.parent) as scratch:
                    src = pan_input(scene, meta, Path(scratch))
                    path = src/'scene.json'
                    pan = json.loads(path.read_text())
                    for n in range(repeats):
                        for k, profile in enumerate(profiles):
                            depth, mode = profile.split('-')
                            path.write_text(json.dumps(dict(pan, bounces=int(depth))))
                            apis = ['dx12', 'vulkan']
                            if (i+j+n+k) % 2:
                                apis.reverse()
                            for api in apis:
                                timing = measure(current/f'{api}.exe', src, src/'take', api,
                                                 1, count,
                                                 TRACE_ROULETTE=str(int(mode == 'roulette')))
                                rgb = frames(src/'take', meta, f'{api}-1')
                                error = metric(ref, rgb)
                                residual = np.abs(display(rgb)-screen)
                                row = dict(scene=name, height=height, api=api, bounces=depth,
                                           mode=mode, repeat=n, **timing, rmse=error['rmse'],
                                           mae=error['mae'], energy=error['energy_ratio'],
                                           display_mae=residual.mean(dtype=np.float64),
                                           bright_mae=residual[bright].mean(dtype=np.float64))
                                if writer is None:
                                    writer = csv.DictWriter(out, row.keys(), lineterminator='\n')
                                    writer.writeheader()
                                writer.writerow(row)
                                out.flush()
                                print(scene.name, profile, api, n, row['fps'], flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('library', type=Path)
    p.add_argument('baseline', type=Path)
    p.add_argument('current', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    p.add_argument('--heights', nargs='+', type=int, choices=SIZES, default=[1080, 1440])
    p.add_argument('--depths', nargs='+', type=int, choices=range(2, 33), default=[4, 6])
    p.add_argument('--frames', type=int, default=48)
    profile = p.add_mutually_exclusive_group()
    profile.add_argument('--paired', action='store_true',
                         help='compare both full-depth and roulette profiles against matching baselines')
    profile.add_argument('--confirm', nargs='+', choices=[f'{d}-{m}' for d in range(2, 33)
                                                         for m in ('full', 'roulette')])
    p.add_argument('--repeats', type=int, default=1)
    args = p.parse_args()
    if args.frames < 4 or args.frames % 4:
        p.error('frames must contain whole A/B/B/A cycles')
    if args.repeats < 1 or (args.repeats != 1 and not args.confirm):
        p.error('repeats requires --confirm and a positive count')
    if args.confirm:
        confirm(args.library.resolve(), args.current.resolve(), args.output.resolve(),
                args.scenes, args.heights, args.frames, args.confirm, args.repeats)
    else:
        compare(args.library.resolve(), args.baseline.resolve(), args.current.resolve(),
                args.output.resolve(), args.scenes, args.heights, args.frames, args.depths, args.paired)
