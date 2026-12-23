"""Run with blender -b --factory-startup --python-exit-code 1 -P check_car_ground.py -- ASSETS."""
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).parent))
import imported


def check(root):
    imported.assemble(root, 'automotive')
    bpy.context.view_layer.update()
    contacts = {}
    for obj in bpy.context.scene.objects:
        if obj.type != 'MESH':
            continue
        if not any('tiretread' in m.name.lower() for m in obj.data.materials if m):
            continue
        for vertex in obj.data.vertices:
            p = obj.matrix_world @ vertex.co
            wheel = (p.x > 0, p.y > 0)
            contacts[wheel] = min(contacts.get(wheel, float('inf')), p.z)
    # The unloaded tire profiles differ slightly between sides. Check
    # actual tread points, independent of the bounding boxes used for scale.
    assert len(contacts) == 4, contacts
    assert abs(min(contacts.values())) < 1e-6, contacts
    assert max(contacts.values()) < .0005, contacts
    print('Tire clearances in metres', contacts)


if __name__ == '__main__':
    check(Path(sys.argv[sys.argv.index('--') + 1]))
