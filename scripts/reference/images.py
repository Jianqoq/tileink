"""Convert linear, row-major RGB32F to archival EXR and Standard previews in Blender."""
import json
import sys
from pathlib import Path
import bpy
import numpy as np


def floats(path, rgb):
    """Read a saved Cycles frame for the optional timing capture."""
    img = bpy.data.images.load(str(path), check_existing=False)
    try:
        arr = np.empty(len(img.pixels), 'f')
        img.pixels.foreach_get(arr)
        arr.reshape(img.size[1], img.size[0], 4)[::-1, :, :3].copy().tofile(rgb)
    finally:
        bpy.data.images.remove(img)


def main(folder, archive=True, info=None):
    scene=bpy.context.scene
    scene.view_settings.view_transform='Standard'
    scene.view_settings.exposure=0
    scene.view_settings.gamma=1
    scene.render.dither_intensity=0
    settings=scene.render.image_settings
    if info is None:
        info=json.loads((folder/'scene.json').read_text())
    w,h=info['width'],info['height']
    rgba=np.ones((h,w,4),np.float32)
    image=bpy.data.images.new('Scene linear output',width=w,height=h,float_buffer=True,alpha=True)
    image.colorspace_settings.name='Linear Rec.709'
    for path in sorted(folder.glob('*.rgb')):
        rgba[:,:,:3]=np.fromfile(path,dtype='<f4').reshape(h,w,3)[::-1]
        if not np.isfinite(rgba).all():
            raise ValueError(f'Non-finite frame {path}')
        image.pixels.foreach_set(rgba.ravel())
        image.update()
        if archive and not path.stem.startswith('cycles-'):
            settings.file_format='OPEN_EXR'
            settings.color_depth='32'
            image.save_render(str(path.with_suffix('.exr')),scene=scene)
        settings.file_format='PNG'
        settings.color_mode='RGB'
        settings.color_depth='8'
        image.save_render(str(path.with_suffix('.png')),scene=scene)
    bpy.data.images.remove(image)


if __name__ == '__main__':
    main(Path(sys.argv[-1]).resolve())
