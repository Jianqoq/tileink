"""Run paired GPU sweeps on fresh Cycles exports. No SDK is downloaded implicitly."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCENES = ['interior', 'workshop', 'glass', 'automotive', 'machine', 'optics']
REUSE = ['di', 'gi', 'pt', 'enhanced']
FILTERS = ['reblur', 'relax', 'rr']
STAGES = ['independent', 'stratified', 'adaptive2', 'raw', 'split', 'control',
          'caustics', *REUSE, 'sharc', 'nrc', *FILTERS]


def options(stage):
    if stage not in STAGES:
        raise ValueError(f'unknown stage {stage}')
    return dict(TRACE_SAMPLING={'adaptive2': 'adaptive', 'independent': 'independent'}
                .get(stage, 'stratified'),
                TRACE_REUSE=stage if stage in REUSE else 'off',
                TRACE_FX=stage, TRACE_FRAMES='120')


def run(*cmd, **env):
    clean = {k: v for k, v in os.environ.items()
             if k not in ('TRACE_SPP', 'TRACE_TIMINGS_ONLY')}
    subprocess.run(cmd, cwd=ROOT, check=True, env=clean | env)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('output', type=Path)
    p.add_argument('--blender', default='blender')
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=SCENES)
    p.add_argument('--stages', nargs='+', choices=STAGES, default=['independent', 'stratified'])
    p.add_argument('--stress', action='store_true', help='include occluder and keyed light')
    args = p.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    dest = root / 'results'
    blender = [args.blender, '-b', '--factory-startup', '-t', '1', '--python-exit-code', '1', '-P']
    binaries = {}
    for backend, flags in [('dx12', []), ('vulkan', ['--no-default-features', '--features', 'vulkan'])]:
        run('cargo', 'build', '--release', *flags, '--example', 'reference_trace')
        src = Path(os.environ.get('CARGO_TARGET_DIR', ROOT/'target'))
        binaries[backend] = root / f'{backend}.exe'
        shutil.copy2(src / 'release/examples/reference_trace.exe', binaries[backend])
    for scene in args.scenes:
        name = ('dyn-' if args.stress else '') + scene
        folder = root / ('lt9-' + name)
        folder.mkdir()
        run(*blender, HERE/'blender_scene.py', '--', folder, '--scene', scene, '--samples',
            '1024', '--frames', '8', '--width', '360', *(['--stress'] if args.stress else []))
        run(*blender, HERE/'images.py', '--', folder)
        for stage in args.stages:
            output = dest / stage / name
            for binary in binaries.values():
                run(binary, folder, 'bench', output, **options(stage))
            shutil.copy2(folder/'scene.json', output)
            run(*blender, HERE/'images.py', '--', output)
    for step in ('sweep', 'performance', 'gallery'):
        run(sys.executable, HERE/f'{step}.py', dest)


if __name__ == '__main__':
    main()
