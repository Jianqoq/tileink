"""Rebuild matched Cycles, DX12 and Vulkan frames from one scene definition."""
import argparse
from datetime import datetime
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--blender', default='blender')
    ap.add_argument('--output', type=Path)
    ap.add_argument('--scene', choices=['workshop','interior','automotive','machine','glass'], default='workshop')
    ap.add_argument('--cpu', action='store_true', help='use CPU for Cycles only')
    ap.add_argument('--width', type=int, default=480)
    ap.add_argument('--frames', type=int, default=3)
    ap.add_argument('--cycles-samples', type=int, default=512)
    ap.add_argument('--samples', type=int, nargs='+', default=[16, 128, 512])
    ap.add_argument('--max-backend-mae', type=float)
    ap.add_argument('--max-reference-rmse', type=float)
    args = ap.parse_args()
    if min(args.frames, args.cycles_samples) < 1 or args.width < 4:
        ap.error('invalid camera or sample count')
    if min(args.samples) < 1 or max(args.samples) > 65536:
        ap.error('sample counts must be in 1..65536')
    out = (args.output or ROOT/'target'/'reference'/datetime.now().strftime('%Y%m%d-%H%M%S')).resolve()
    # Fresh directories prevent stale frames from passing after a failed render.
    out.mkdir(parents=True, exist_ok=False)
    print(f'Output folder {out}', flush=True)

    def run(*cmd):
        subprocess.run(cmd, cwd=ROOT, check=True)

    blender = [args.blender, '-b', '--factory-startup', '-t', '1', '--python-exit-code', '1', '-P']
    run(*blender, HERE/'blender_scene.py', '--', out, '--scene', args.scene,
        '--width', str(args.width), '--frames', str(args.frames),
        '--samples', str(args.cycles_samples), *(['--cpu'] if args.cpu else []))
    counts = [str(n) for n in sorted(set(args.samples))]
    for flags in ([], ['--no-default-features', '--features', 'vulkan']):
        for count in counts:
            run('cargo', 'run', '--release', *flags, '--example', 'reference_trace',
                '--', out, count)
    run(*blender, HERE/'images.py', '--', out)
    checks = []
    if args.max_backend_mae is not None:
        checks.extend(['--max-backend-mae', str(args.max_backend_mae)])
    if args.max_reference_rmse is not None:
        checks.extend(['--max-reference-rmse', str(args.max_reference_rmse)])
    run(sys.executable, HERE/'compare.py', out, *counts, *checks)


if __name__ == '__main__':
    main()
