"""Build the reusable native-resolution Blender/Cycles library, one GPU job at a time."""
import argparse
from pathlib import Path

from benchmark import HERE, run


SIZES = {1080: 1920, 1440: 2560, 2160: 3840}
# Exporter scene, Blender studio light, yaw in degrees, extra lighting.
SCENES = {
    'car': ('automotive', 'courtyard', 25, False),
    'watch': ('machine', 'studio', 110, True),
    'lounge': ('lounge', 'forest', -35, True),
    'atrium': ('atrium', 'city', 65, False),
}


def export_args(name, height, assets, worlds, samples, turn=0):
    scene, light, yaw, panels = SCENES[name]
    args = ['--scene', scene, '--width', str(SIZES[height]), '--height', str(height),
            '--hdri', worlds / (light+'.exr'), '--yaw', str(yaw), '--samples', str(samples)]
    if name != 'atrium':
        args += ['--assets', assets]
    if not panels:
        args.append('--world-only')
    if turn:
        args += ['--turn', str(turn), '--frames', '3']
    return args


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--blender', default='blender')
    parser.add_argument('--assets', type=Path, required=True)
    parser.add_argument('--worlds', type=Path, required=True)
    parser.add_argument('--samples', type=int, default=512)
    parser.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    parser.add_argument('--heights', nargs='+', type=int, choices=SIZES, default=list(SIZES))
    parser.add_argument('--turn', type=float, default=0, help='rotating sequence, degrees per step')
    args = parser.parse_args()
    if args.samples < 1:
        parser.error('expected a positive sample count')
    for name in args.scenes:
        for height in args.heights:
            folder = args.output.resolve() / f'{name}-{height}'
            folder.mkdir(parents=True, exist_ok=False)
            print('Rendering', folder, flush=True)
            run(args.blender, '-b', '--factory-startup', '-t', '1', '--python-exit-code', '1',
                '-P', HERE/'blender_scene.py', '--', folder,
                *export_args(name, height, args.assets.resolve(), args.worlds.resolve(),
                             args.samples, args.turn))


if __name__ == '__main__':
    main()
