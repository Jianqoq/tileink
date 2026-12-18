"""Measure the public viewport including visibility, transport and display."""
import argparse
import csv
import filecmp
import json
import shutil
from tempfile import TemporaryDirectory
from pathlib import Path

from benchmark import run
from compare import frames, metric
from native_scenes import SCENES, SIZES
from native_sweep import reference
from sweep import convergence


def pan_input(folder, meta, root):
    """Alternate a small translation with a held frame. Frame 12 is the reference pose."""
    for source in [folder/'triangles.bin', folder/'environment.f32', *folder.glob('base-*.rgba')]:
        shutil.copyfile(source, root/source.name)
    [camera] = meta['cameras']
    other = dict(camera)
    for key in ('eye', 'target'):
        x, y, z = camera[key]
        other[key] = [x+.01, y, z]
    (root/'scene.json').write_text(json.dumps(dict(meta, cameras=[camera, other])))
    return root


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('library', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('binaries', type=Path)
    parser.add_argument('--mode', choices=['hybrid', 'path'], default='hybrid')
    parser.add_argument('--apis', nargs='+', choices=['dx12', 'vulkan'], default=['dx12', 'vulkan'])
    parser.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    parser.add_argument('--heights', nargs='+', type=int, choices=SIZES, default=list(SIZES))
    parser.add_argument('--spp', nargs='+', type=int, default=[1, 4])
    parser.add_argument('--frames', type=int, default=24)
    parser.add_argument('--pan', action='store_true')
    parser.add_argument('--verify', type=Path, help='compare every RGB byte with a prior run')
    args = parser.parse_args()
    if args.frames <= 0 or args.spp[0] != 1 or sorted(set(args.spp)) != args.spp:
        parser.error('expected positive frame count and sorted budgets beginning at 1')
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    writer = None
    with TemporaryDirectory(dir=root) as scratch, (root/'results.csv').open('w', newline='') as out:
        for name in args.scenes:
            signature = None
            for height in args.heights:
                folder = args.library.resolve()/f'{name}-{height}'
                inputs = reference(folder, height)
                if signature and inputs != signature:
                    raise ValueError(f'inconsistent resolution inputs for {name}')
                signature = inputs
                meta = json.loads((folder/'scene.json').read_text())
                if len(meta['cameras']) != 1:
                    raise ValueError('expected one fixed camera')
                ref = frames(folder, meta, 'cycles')
                source = pan_input(folder, meta, Path(scratch)) if args.pan else folder
                for api in args.apis:
                    for n in args.spp:
                        dst = root/folder.name
                        if args.verify:
                            # Keep only timings and receipts from repeated runs.
                            dst = Path(scratch)/folder.name
                        run(args.binaries.resolve()/f'{api}.exe', source, 'live', dst,
                            TRACE_MODE=args.mode, TRACE_LINEAR='1', TRACE_SPP=str(n),
                            TRACE_FRAMES=str(args.frames))
                        with (dst/f'{api}.csv').open(newline='') as stream:
                            [timing] = csv.DictReader(stream)
                        if int(timing['spp']) != n or int(timing['frames']) != args.frames:
                            raise ValueError('unmatched viewport run')
                        with (dst/f'{api}-{n}-passes.csv').open(newline='') as stream:
                            passes = {p['pass']: float(p['mean_ms']) for p in csv.DictReader(stream)}
                        data = frames(dst, meta, f'{api}-{n}')
                        quality = metric(ref, data)
                        elapsed = float(timing['median'])
                        if n == 1:
                            first_ms = elapsed
                            first_error = quality['rmse']
                        row = dict(scene=folder.name, width=meta['width'], height=height,
                                   cycles_spp=meta['samples'], api=api, mode=args.mode, **timing,
                                   visibility_ms=passes.get('Primary visibility', 0),
                                   raster_ms=passes.get('Raster visibility', 0),
                                   resolve_ms=passes.get('G-buffer resolve', 0),
                                   transport_ms=passes['Ray transport'], display_ms=passes['Ray display'],
                                   rmse=quality['rmse'], mae=quality['mae'], p99_error=quality['p99'],
                                   energy=quality['energy_ratio'],
                                   convergence=convergence(first_error, quality['rmse'], 1, n),
                                   time_convergence=convergence(first_error, quality['rmse'], first_ms, elapsed))
                        initial = dst/f'{api}-{n}-initial.txt'
                        if initial.exists():
                            row['initial_passes'] = '|'.join(initial.read_text().splitlines())
                        if args.verify:
                            for i in range(2 if args.pan else 1):
                                name_rgb = f'{api}-{n}-{i}.rgb'
                                saved = args.verify/folder.name/name_rgb
                                if not filecmp.cmp(saved, dst/name_rgb, shallow=False):
                                    raise ValueError(f'changed capture for {saved}')
                            row['verified_frames'] = 2 if args.pan else 1
                        if writer is None:
                            writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                            writer.writeheader()
                        writer.writerow(row)
                        out.flush()
                        print(folder.name, api, n, elapsed, passes, flush=True)


if __name__ == '__main__':
    main()
