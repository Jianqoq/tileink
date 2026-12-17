"""Generate a local review page. Only completed paired sequences are selectable."""
import argparse
import json
from pathlib import Path


def build(root, prefix):
    stages = {}
    for csv in sorted(root.glob('*/*/vulkan.csv')):
        folder = csv.parent
        scene, stage = folder.name, folder.parent.name
        if stage == 'base':
            continue
        reference = root.parent / (prefix+scene)
        meta = json.loads((reference / 'scene.json').read_text())
        n = len(meta['cameras'])
        if not n or not all((reference/f'cycles-{i}.png').exists() for i in range(n)):
            raise ValueError(f'{scene} is missing reference images')
        if all((folder/f'{api}-{s}-{i}.png').exists()
               for s in (1,2,4,8,16) for i in range(n) for api in ('dx12','vulkan')):
            stages.setdefault(scene, dict(frames=n, samples=meta['samples'], modes=[]))['modes'].append(stage)
    if not stages:
        raise ValueError("No complete preview pairs")
    page = (Path(__file__).parent/'gallery.html').read_text(encoding='utf-8')
    data = json.dumps([stages, prefix]).replace('<', r'\u003c')
    (root/'review.html').write_text(page.replace('/*DATA*/', data), encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('root', type=Path)
    parser.add_argument('--prefix', default='lt9-')
    args = parser.parse_args()
    build(args.root, args.prefix)
