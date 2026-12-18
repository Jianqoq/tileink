"""Compare integrated and deferred Hybrid over the same A/B/B/A camera sequence."""
import argparse
import csv
import filecmp
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from benchmark import run
from compare import frames, metric
from native_scenes import SCENES, SIZES
from native_sweep import reference
from viewport_review import delta
from viewport_sweep import pan_input


def measure(binary, source, dst, api, direct, spp, count, **controls):
    run(binary, source, 'live', dst, TRACE_MODE='hybrid',
        TRACE_DIRECT='integrated' if direct == 'integrated' else 'deferred',
        TRACE_LINEAR='1', TRACE_SPP=str(spp), TRACE_FRAMES=str(count), **controls)
    with (dst/f'{api}.csv').open(newline='') as f:
        [row] = csv.DictReader(f)
    with (dst/f'{api}-{spp}-passes.csv').open(newline='') as f:
        passes = {r['pass']: float(r['mean_ms']) for r in csv.DictReader(f)}
    transport = 'Hybrid lighting' if 'Hybrid lighting' in passes else 'Ray transport'
    separate = 'Deferred direct' in passes
    fused = 'Hybrid lighting' in passes
    if (int(row['frames']) != count or int(row['spp']) != spp
            or (separate and fused)
            or (direct == 'previous' and not separate)
            or (direct == 'fused' and not fused)
            or (separate or fused) != (direct != 'integrated')
            or any(passes[k] <= 0 for k in ('Raster visibility', 'G-buffer resolve', transport))):
        raise ValueError(f'unexpected submission sequence {direct}: {passes}')
    return dict(direct=direct, fused=fused, **row, raster_ms=passes['Raster visibility'],
                resolve_ms=passes['G-buffer resolve'], direct_ms=passes.get('Deferred direct', 0),
                transport_ms=passes[transport], display_ms=passes['Ray display'])


def pairs(baseline, backends):
    if backends:
        yield [('dx12', 'fused'), ('vulkan', 'fused')]
    else:
        modes = ('previous', 'fused') if baseline else ('integrated', 'deferred')
        for api in ('dx12', 'vulkan'):
            yield [(api, mode) for mode in modes]


def compare(library, binaries, folder, scenes, heights, spp, count, baseline=None, backends=False):
    folder.mkdir(parents=True, exist_ok=False)
    writer = None
    with (folder/'results.csv').open('x', newline='') as out:
        for model_index, model in enumerate(scenes):
            signature = None
            for level, h in enumerate(heights):
                scene = library/f'{model}-{h}'
                inputs = reference(scene, h)
                if signature is not None and signature != inputs:
                    raise ValueError(f'changed inputs for {model}')
                signature = inputs
                meta = json.loads((scene/'scene.json').read_text())
                ref = frames(scene, meta, 'cycles')
                with TemporaryDirectory(dir=folder) as scratch:
                    source = pan_input(scene, meta, Path(scratch))
                    for index, group in enumerate(pairs(baseline, backends)):
                        if (model_index + level + index) % 2:
                            group.reverse()
                        shots, shifted, rows = [], [], []
                        for order, (api, mode) in enumerate(group):
                            dst = source/f'{api}-{mode}'
                            build = baseline if mode == 'previous' else binaries
                            timing = measure(build/f'{api}.exe', source, dst, api, mode, spp, count)
                            rgb = frames(dst, meta, f'{api}-{spp}')
                            error = metric(ref, rgb)
                            shots.append(rgb)
                            shifted.append(dst/f'{api}-{spp}-1.rgb')
                            rows.append(dict(scene=scene.name, api=api, order=order,
                                             width=meta['width'], height=h, cycles_spp=meta['samples'],
                                             **timing, rmse=error['rmse'], mae=error['mae'],
                                             energy=error['energy_ratio']))
                        diff = metric(*shots)
                        # Only camera A has a Cycles reference. Check camera B
                        # against its own matched render, never against A.
                        translated, outliers = delta(shifted, meta['width']*h)
                        for row in rows:
                            row.update(pair_rmse=diff['rmse'], pair_peak=diff['peak'],
                                       shifted_identical=filecmp.cmp(*shifted, shallow=False),
                                       shifted_rmse=translated, shifted_outliers=outliers)
                            if writer is None:
                                writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                                writer.writeheader()
                            writer.writerow(row)
                        out.flush()
                        print(scene.name, spp, [(r['api'], r['direct'], r['median']) for r in rows],
                              'delta', diff['rmse'], flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('library', type=Path)
    p.add_argument('binaries', type=Path)
    p.add_argument('output', type=Path)
    target = p.add_mutually_exclusive_group()
    target.add_argument('--baseline', type=Path, help='compare a two-pass Deferred build to fused')
    target.add_argument('--backends', action='store_true', help='pair DX12 and Vulkan in fused mode')
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    p.add_argument('--heights', nargs='+', type=int, choices=SIZES, default=list(SIZES))
    p.add_argument('--spp', type=int, choices=range(1, 5), default=1)
    p.add_argument('--frames', type=int, default=24)
    args = p.parse_args()
    if args.frames < 4 or args.frames % 4:
        p.error('timed sequence must contain whole A/B/B/A cycles')
    compare(args.library.resolve(), args.binaries.resolve(), args.output.resolve(),
            args.scenes, args.heights, args.spp, args.frames,
            args.baseline.resolve() if args.baseline else None, args.backends)
