"""Run paired GPU sweeps on fresh Cycles exports. No SDK is downloaded implicitly."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCENES = ['interior', 'workshop', 'glass', 'automotive', 'machine', 'optics', 'water']
REUSE = ['di', 'gi', 'pt', 'enhanced']
FILTERS = ['reblur', 'relax', 'rr']
STAGES = ['independent', 'stratified', 'adaptive2', 'raw', 'split', 'control',
          'caustics', *REUSE, 'sharc', 'nrc', *FILTERS]
INDUSTRIAL = ('interior', 'glass', 'automotive', 'machine')
EXPERIMENTS = {
    'vcm': dict(TRACE_FX='vcm'),
    'photons': dict(TRACE_FX='photons'),
    'world-bank': dict(TRACE_GUIDING='on', TRACE_REUSE='enhanced', TRACE_FX='enhanced'),
    'blue': dict(TRACE_SAMPLING='blue'),
    'sorted': dict(TRACE_SCHEDULE='sorted'),
    'wave': dict(TRACE_SCHEDULE='wave'),
    'guided': dict(TRACE_GUIDING='on'),
    'conditional': dict(TRACE_LIGHTING='conditional'),
    'fanout': dict(TRACE_FX='caustics4'),
    **{'interval-'+cache: dict(TRACE_FX=cache+'4') for cache in ('nrc', 'sharc')},
    **{prefix+'-'+fx: dict(TRACE_FX=fx, TRACE_OPTICS=optics)
       for prefix, optics in [('primary', 'off'), ('optical', 'on')] for fx in FILTERS},
}


def export_settings(scene):
    if scene == 'frosted':
        return 'glass', ['--glass-roughness', '0.58']
    if scene.startswith('finish-') and scene[7:] in INDUSTRIAL:
        return scene[7:], ['--finishes']
    if scene.startswith('detail-') and scene[7:] in INDUSTRIAL:
        return scene[7:], ['--detail']
    if scene not in SCENES:
        raise ValueError(f'unknown scene {scene}')
    return scene, []


def options(stage):
    if stage in EXPERIMENTS:
        return options('stratified') | EXPERIMENTS[stage]
    if stage not in STAGES:
        raise ValueError(f'unknown stage {stage}')
    return dict(TRACE_SAMPLING={'adaptive2': 'adaptive', 'independent': 'independent'}
                .get(stage, 'stratified'),
                TRACE_REUSE=stage if stage in REUSE else 'off',
                TRACE_FX=stage, TRACE_FRAMES='120')


def run(*cmd, **env):
    clean = {k: v for k, v in os.environ.items()
             if not k.startswith('TRACE_')}
    if len(cmd) > 2 and cmd[2] == 'live':
        # Some Windows runners give each invocation a new LOCALAPPDATA.
        # Keep verified shader artifacts across runs, honoring user overrides.
        target = Path(clean.get('CARGO_TARGET_DIR', ROOT/'target'))
        clean.setdefault('TILEINK_NATIVE_SHADER_CACHE_DIR', str(target/'reference-shaders'))
    subprocess.run(cmd, cwd=ROOT, check=True, env=clean | env)


def build_binaries(root):
    binaries = {}
    for backend, flags in [('dx12', []), ('vulkan', ['--no-default-features', '--features', 'vulkan'])]:
        run('cargo', 'build', '--release', *flags, '--example', 'reference_trace')
        src = Path(os.environ.get('CARGO_TARGET_DIR', ROOT/'target'))
        binaries[backend] = root / f'{backend}.exe'
        shutil.copy2(src / 'release/examples/reference_trace.exe', binaries[backend])
    return binaries


def measure(binaries, folder, output, stage, spp, timings, settle=0, target_error=None):
    controls = options(stage) | dict(TRACE_FRAMES=str(timings), TRACE_SETTLE=str(settle))
    if target_error is not None:
        controls['TRACE_TARGET_ERROR'] = str(target_error)
    for api, binary in binaries.items():
        if spp == [1,2,4,8,16]:
            run(binary, folder, 'bench', output, **controls)
            continue
        path = output/f'{api}.csv'
        rows = []
        for count in spp:
            run(binary, folder, 'bench', output, TRACE_SPP=str(count), **controls)
            header, row = path.read_text().splitlines()
            rows.append(row)
        path.write_text('\n'.join([header, *rows])+'\n')
    shutil.copy2(folder/'scene.json', output)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('output', type=Path)
    p.add_argument('--blender', default='blender')
    p.add_argument('--scenes', nargs='+', choices=[*SCENES, 'frosted', *('detail-'+s for s in INDUSTRIAL), *('finish-'+s for s in INDUSTRIAL)],
                   default=SCENES)
    p.add_argument('--stages', nargs='+', choices=[*STAGES, *EXPERIMENTS], default=['independent', 'stratified'])
    p.add_argument('--assets', type=Path, help='local directory of Khronos GLBs, industrial layouts only')
    p.add_argument('--width', type=int, default=360)
    p.add_argument('--height', type=int)
    p.add_argument('--samples', type=int, default=1024, help='Cycles samples')
    p.add_argument('--frames', type=int, default=8, help='matched camera count')
    p.add_argument('--spp', nargs='+', type=int, default=[1,2,4,8,16])
    p.add_argument('--timings', type=int, default=120)
    p.add_argument('--stress', action='store_true', help='include occluder and keyed light')
    args = p.parse_args()
    if args.assets and any(name not in INDUSTRIAL for name in args.scenes):
        p.error('imported layouts require --scenes automotive interior machine glass or a subset')
    if args.spp[0] != 1 or sorted(set(args.spp)) != args.spp:
        p.error('expected increasing SPP starting at 1')
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    dest = root / 'results'
    blender = [args.blender, '-b', '--factory-startup', '-t', '1', '--python-exit-code', '1', '-P']
    binaries = build_binaries(root)
    for scene in args.scenes:
        model, extra = export_settings(scene)
        if args.assets:
            extra.extend(['--assets', args.assets.resolve()])
        if args.height is not None:
            extra.extend(['--height', str(args.height)])
        name = ('dyn-' if args.stress else '') + ('cad-' if args.assets else '') + scene
        folder = root / ('lt9-' + name)
        folder.mkdir()
        run(*blender, HERE/'blender_scene.py', '--', folder, '--scene', model, *extra, '--samples',
            str(args.samples), '--frames', str(args.frames), '--width', str(args.width), *(['--stress'] if args.stress else []))
        run(*blender, HERE/'images.py', '--', folder)
        for stage in args.stages:
            output = dest / stage / name
            measure(binaries, folder, output, stage, args.spp, args.timings)
            run(*blender, HERE/'images.py', '--', output)
    for step in ('sweep', 'performance', 'gallery'):
        run(sys.executable, HERE/f'{step}.py', dest)


if __name__ == '__main__':
    main()
