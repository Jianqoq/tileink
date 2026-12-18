"""At one fixed SPP, compare the previous allocator with stricter and looser targets."""
import argparse
import csv
import json
from pathlib import Path

from benchmark import measure
from compare import frames, metric
from native_review import allocation_stats
from native_scenes import SCENES, SIZES
from native_sweep import reference


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('library', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--before', type=Path, required=True)
    p.add_argument('--after', type=Path, required=True)
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    p.add_argument('--height', type=int, choices=SIZES, default=1080)
    p.add_argument('--spp', type=int, default=8)
    p.add_argument('--settle', type=int, default=12)
    p.add_argument('--timings', type=int, default=24)
    args = p.parse_args()
    if not 3 <= args.spp <= 65536 or args.settle < 3 or args.timings < 1:
        p.error('expected 3..65536 samples, at least 3 history frames and positive timings')
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    with (root/'results.csv').open('w', newline='') as out:
        writer = None
        for scene in args.scenes:
            folder = args.library.resolve()/f'{scene}-{args.height}'
            reference(folder, args.height)
            meta = json.loads((folder/'scene.json').read_text())
            if len(meta['cameras']) != 1:
                p.error('expected one fixed view')
            ref = frames(folder, meta, 'cycles')
            for api in ('dx12', 'vulkan'):
                for target in (None, 0, 0.005, 0.01, 0.02):
                    old = target is None
                    build = args.before if old else args.after
                    run = 'before' if old else f'target-{target}'
                    stage = 'adaptive2'
                    dest = root/run/stage/folder.name
                    print(folder.name, api, run, flush=True)
                    measure({api: build.resolve()/f'{api}.exe'}, folder, dest, stage,
                            [args.spp], args.timings, args.settle, target)
                    with (dest/f'{api}.csv').open(newline='') as f:
                        [timing] = csv.DictReader(f)
                    data = frames(dest, meta, f'{api}-{args.spp}')
                    score = metric(ref, data)
                    row = dict(scene=folder.name, width=meta['width'], height=meta['height'],
                               cameras=1, cycles_spp=meta['samples'], settle=args.settle,
                               api=api, run=run, stage=stage, target_error=target,
                               **timing, rmse=score['rmse'], mae=score['mae'],
                               p99_error=score['p99'], energy=score['energy_ratio'])
                    stats = allocation_stats(root, row) if not old else (None, None, None)
                    row['actual_spp'], row['reduced_fraction'], row['extra_fraction'] = stats
                    if writer is None:
                        writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                        writer.writeheader()
                    writer.writerow(row)
                    out.flush()


if __name__ == '__main__':
    main()
