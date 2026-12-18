"""Fixed-budget experiments for the fused Hybrid viewport, in scene-linear RGB."""
import argparse
import csv
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from compare import frames, metric
from direct_sweep import measure
from native_scenes import SCENES
from native_sweep import reference
from viewport_sweep import pan_input


def rig():
    # 8 columns of 4 spotlights, narrower than a full hemisphere.
    return [([.16*(x-3.5), .18*y-.50, .70], [0, .35, -1],
             [.65-.06*x, .35+.02*y, .18+.06*x], [.09, .19])
            for x in range(8) for y in range(4)]


def experiment(library, binaries, output, scenes, count):
    output.mkdir(parents=True, exist_ok=False)
    writer = None
    with (output/'results.csv').open('x', newline='') as out:
        for name in scenes:
            spots = name == 'spots'
            scene = library/('lounge-1080' if spots else name+'-1080')
            reference(scene, 1080)
            meta = json.loads((scene/'scene.json').read_text())
            if spots:
                meta.update(environment=None, sky=[0, 0, 0], bounces=0)
                for mesh in meta['meshes']:
                    mesh['emission'] = [0, 0, 0]
            else:
                ref = frames(scene, meta, 'cycles')
            saved = output/name
            saved.mkdir()
            (saved/'scene.json').write_text(json.dumps(meta))
            with TemporaryDirectory(dir=output) as temp:
                source = pan_input(scene, meta, Path(temp))
                for api in ['dx12', 'vulkan']:
                    binary = binaries/f'{api}.exe'

                    def render(mode, spp, n, **settings):
                        dst = source/mode
                        timing = measure(binary, source, dst, api, mode, spp, n, **settings)
                        return frames(dst, meta, f'{api}-{spp}'), timing

                    if spots:
                        # Eight or fewer punctual sources take the exact path
                        # without any cluster culling. Sum four disjoint sets.
                        lamps = rig()
                        ref = sum(render('fused', 1, 4, TRACE_SPOTS=json.dumps(lamps[i:i+8]))[0]
                                  .astype('d') for i in range(0, len(lamps), 8))
                        if not ref.mean() > 0:
                            raise ValueError('unlit rig')
                        if api == 'dx12':
                            ref.astype('<f4').tofile(saved/'reference.rgb')
                        cases = [('tree', 1, dict(TRACE_SPOTS=json.dumps(lamps))),
                                 ('cluster', 1, dict(TRACE_SPOTS=json.dumps(lamps)))]
                    else:
                        cases = [
                            ('raw', 1, {}),
                            ('spatial', 1, dict(TRACE_INDIRECT_DENOISE='[1,0.6,0.35]')),
                        ]
                    if api == 'vulkan':
                        cases.reverse()
                    for case, spp, options in cases:
                        mode = 'integrated' if case == 'tree' else 'fused'
                        image, timing = render(mode, spp, count, **options)
                        error = metric(ref, image)
                        if api == 'dx12':
                            image.tofile(saved/f'{case}.rgb')
                        row = dict(scene=name, api=api, case=case, **timing, rmse=error['rmse'],
                                   mae=error['mae'], energy=error['energy_ratio'],
                                   peak=error['peak'], p99_error=error['p99'])
                        if writer is None:
                            writer = csv.DictWriter(out, tuple(row), lineterminator='\n')
                            writer.writeheader()
                        writer.writerow(row)
                        out.flush()
                        print(name, api, case, row['median'], row['rmse'], row['energy'], flush=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('library', type=Path)
    p.add_argument('binaries', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--scenes', nargs='+', choices=[*SCENES, 'spots'], default=['spots', *SCENES])
    p.add_argument('--frames', type=int, default=24)
    args = p.parse_args()
    if args.frames < 4 or args.frames % 4:
        p.error('timed sequence must contain whole A/B/B/A cycles')
    experiment(args.library.resolve(), args.binaries.resolve(), args.output.resolve(),
               args.scenes, args.frames)
