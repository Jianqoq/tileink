"""Measure native DX12/Vulkan paths against a fixed library without resampling it."""
import argparse
import csv
import json
from hashlib import sha256
from pathlib import Path

import numpy as np

from benchmark import build_binaries, measure
from native_scenes import SCENES, SIZES
from sweep import sweep


def reference(folder, height):
    meta = json.loads((folder/'scene.json').read_text())
    if (meta['width'], meta['height']) != (SIZES[height], height):
        raise ValueError(f'wrong native dimensions in {folder}')
    if not meta['cameras'] or meta['samples'] <= 0:
        raise ValueError(f'incomplete reference in {folder}')
    world = meta.get('environment', {})
    w, h = world.get('size', (0, 0))
    if not world.get('source') or min(w, h) <= 0 or (
            folder/'environment.f32').stat().st_size != w*h*12:
        raise ValueError(f'invalid panorama in {folder}')
    for i in range(len(meta['cameras'])):
        if (folder/f'cycles-{i}.rgb').stat().st_size != SIZES[height]*height*12:
            raise ValueError(f'incomplete reference image in {folder}')
    # A changed camera, material, mesh or sky invalidates a resolution comparison.
    signature = {k: v for k, v in meta.items() if k not in ('width','height')}
    # Evaluated bevel UVs can vary by a few ULPs across Blender processes.
    # Ignore unused channels only. Textured groups still compare bit for bit.
    vertices = np.frombuffer((folder/'triangles.bin').read_bytes(), dtype='<f4').reshape(-1, 8)
    digest = sha256()
    start = 0
    for mesh in meta['meshes']:
        if mesh['count'] <= 0 or mesh['count'] % 3:
            raise ValueError(f'incomplete triangle in {folder}')
        end = start + mesh['count']
        columns = 6 if mesh.get('texture') is None else 8
        digest.update(np.ascontiguousarray(vertices[start:end, :columns]))
        start = end
    if not start or start != len(vertices):
        raise ValueError(f'incorrect vertex count in {folder}')
    signature['triangles.bin'] = digest.hexdigest()
    for path in [folder/'environment.f32', *sorted(folder.glob('base-*.rgba'))]:
        signature[path.name] = sha256(path.read_bytes()).hexdigest()
    return signature


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('library', type=Path)
    p.add_argument('output', type=Path)
    p.add_argument('--binaries', type=Path, help='existing dx12.exe and vulkan.exe builds')
    p.add_argument('--scenes', nargs='+', choices=SCENES, default=list(SCENES))
    p.add_argument('--heights', nargs='+', type=int, choices=SIZES, default=list(SIZES))
    p.add_argument('--stages', nargs='+', choices=['stratified','adaptive2','guided'], default=['stratified'])
    p.add_argument('--spp', nargs='+', type=int, default=[1,2,4,8])
    p.add_argument('--timings', type=int, default=48)
    p.add_argument('--settle', type=int, default=5, help='fixed-camera frames before quality capture')
    p.add_argument('--target-error', type=float, help='adaptive standard error in log2(1 + Y), 0 for full sampling')
    args = p.parse_args()
    if args.spp[0] != 1 or sorted(set(args.spp)) != args.spp or args.spp[-1] > 65536:
        p.error('expected increasing SPP from 1 to at most 65536')
    if args.timings < 1 or args.settle < 0:
        p.error('invalid timing or settling frame count')
    if args.target_error is not None and (not np.isfinite(args.target_error) or args.target_error < 0):
        p.error('expected a finite non-negative target error')
    jobs = []
    for name in args.scenes:
        first = None
        for height in args.heights:
            folder = args.library.resolve()/f'{name}-{height}'
            meta = reference(folder, height)
            if first is not None and first != meta:
                p.error(f'unmatched inputs across resolutions for {name}')
            if args.settle and len(meta['cameras']) != 1:
                p.error('use --settle 0 for camera or lighting sequences')
            first = meta
            jobs.append((folder, meta, height))

    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    binaries = (build_binaries(root) if not args.binaries else
                {api: args.binaries.resolve()/f'{api}.exe' for api in ('dx12','vulkan')})
    with (root/'results.csv').open('w', newline='') as out:
        writer = None
        for folder, meta, height in jobs:
            for stage in args.stages:
                print(folder.name, stage, flush=True)
                dest = root/stage/folder.name
                target = args.target_error if stage == 'adaptive2' else None
                measure(binaries, folder, dest, stage, args.spp, args.timings, args.settle, target)
                for row in sweep(folder, dest):
                    row.update(width=SIZES[height], height=height, settle=args.settle,
                               cycles_spp=meta['samples'], cameras=len(meta['cameras']),
                               triangles=sum(m['count'] for m in meta['meshes'])//3,
                               hdri=meta['environment']['source'])
                    if target is not None:
                        row['target_error'] = target
                    elif args.target_error is not None:
                        row['target_error'] = None
                    if writer is None:
                        writer = csv.DictWriter(out, tuple(row))
                        writer.writeheader()
                    writer.writerow(row)
                out.flush()


if __name__ == '__main__':
    main()
