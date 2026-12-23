"""Import the same geometry into both renderers with matched constant materials.

The Khronos files are supplied locally. No texture, logo, decal, clearcoat
or fabric extension is baked into just one of the two renders.
"""
from hashlib import sha256
from math import radians

import bpy
import bmesh
from mathutils import Matrix, Vector
from mathutils.bvhtree import BVHTree
import workshop

sources = {}


def surface(original, serial):
    name = original.name.lower() if original else ''
    glass = 'glass' in name.replace('-', ' ').split()
    metal = any(t in name for t in ('metal', 'hardware', 'bezel', 'mechanical', 'clasp'))
    color = (.44, .46, .48)
    rough = .27 if metal else .52
    if original and original.use_nodes:
        node = next((n for n in original.node_tree.nodes if n.type == 'BSDF_PRINCIPLED'), None)
        if node:
            inputs = node.inputs
            if not inputs['Base Color'].is_linked:
                color = tuple(inputs['Base Color'].default_value[:3])
            if not inputs['Roughness'].is_linked:
                rough = inputs['Roughness'].default_value
            if not inputs['Metallic'].is_linked:
                metal = inputs['Metallic'].default_value
            glass |= inputs['Transmission Weight'].default_value > .5
    if glass:
        color, metal, rough = (.994, .998, 1.), 0., .032
    elif 'paint' in name:
        color, metal, rough = (.014, .155, .214), .73, .22
    elif 'fabric' in name:
        color, rough = (.068, .196, .238), .68
    elif any(t in name for t in ('rubber', 'tire', 'plastic', 'carbon', 'face')):
        color = (.03, .035, .041)
    return workshop.finish(f'Asset {serial:04} {name[:32]}', color, float(metal), rough, glass)


def close_sheet(ob):
    """Do not feed self-intersecting shells to either medium stack."""
    shell = ob.modifiers.new('Closed optical sheet', 'SOLIDIFY')
    shell.thickness = .00045 / max(ob.scale.length / 3**.5, 1e-8)
    shell.thickness_clamp = .42
    shell.offset = 0
    for _ in range(8):
        mesh = bmesh.new()
        try:
            mesh.from_object(ob, bpy.context.evaluated_depsgraph_get())
            mesh.faces.ensure_lookup_table()
            tree = BVHTree.FromBMesh(mesh)
            if all(edge.is_manifold and edge.is_contiguous for edge in mesh.edges) and not any(
                i < j and not set(mesh.faces[i].verts).intersection(mesh.faces[j].verts)
                for i, j in tree.overlap(tree)
            ):
                return
        finally:
            mesh.free()
        shell.thickness *= .5
    raise ValueError(f'cannot construct nonintersecting solid glass for {ob.name}')


def place(root, name, span, center, angle=0, *, ground=False):
    path = root / (name+'.glb')
    sources[name] = sha256(path.read_bytes()).hexdigest()
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=str(path.resolve()), import_pack_images=False)
    added = set(bpy.data.objects)-before
    shapes = sorted((ob for ob in added if ob.type == 'MESH'), key=lambda ob: ob.name)
    if not shapes:
        raise ValueError(f'no geometry in {name}')
    # Freeze the evaluated transform before detaching imported hierarchies.
    bpy.context.view_layer.update()
    rotation = Matrix.Rotation(radians(angle), 4, 'Z')
    poses = [rotation @ ob.matrix_world for ob in shapes]
    bounds = [pose @ Vector(corner) for ob, pose in zip(shapes, poses) for corner in ob.bound_box]
    lo, hi = [Vector([op(col) for col in zip(*bounds)]) for op in (min, max)]
    pivot = (lo+hi)/2
    # Rotated local bounds can extend below every point of a wheel.
    # Move the assembly as a rigid unit, keeping its scale and XY framing.
    pivot.z = min((pose @ v.co).z for ob, pose in zip(shapes, poses)
                  for v in ob.data.vertices) if ground else lo.z
    transform = Matrix.Translation(Vector(center)) @ Matrix.Scale(span/max(hi-lo), 4) @ Matrix.Translation(-pivot)
    converted = {}
    for ob, pose in zip(shapes, poses):
        ob.parent = None
        ob.animation_data_clear()
        ob.matrix_world = transform @ pose
        ob.data = ob.data.copy()
        if not ob.data.materials:
            ob.data.materials.append(None)
        for i, slot in enumerate(ob.material_slots):
            original = slot.material
            if original not in converted:
                converted[original] = surface(original, len(workshop.materials))
            slot.link = 'DATA'
            ob.data.materials[i] = converted[original]
        # Authoring packages often represent windshields as open sheets.
        # Give both renderers an actual pair of optical boundaries. Do
        # not thicken the walls of an already watertight container.
        if all(workshop.materials[m.name]['glass'] for m in ob.data.materials):
            mesh = bmesh.new()
            mesh.from_mesh(ob.data)
            # UV/normal seams often duplicate vertices on a closed shell.
            # Detect true holes on geometry, not on the split attribute mesh.
            bmesh.ops.remove_doubles(mesh, verts=list(mesh.verts), dist=1e-7)
            opened = any(edge.is_boundary for edge in mesh.edges)
            if opened:
                mesh.to_mesh(ob.data)
            mesh.free()
            if opened:
                close_sheet(ob)
    for ob in added-set(shapes):
        bpy.data.objects.remove(ob, do_unlink=True)


def assemble(root, scene):
    sources.clear()
    if scene == 'interior':
        place(root, 'SheenWoodLeatherSofa', .52, (-.105, .228, .001))
        place(root, 'SheenChair', .226, (.206, .024, .001), -32)
    elif scene == 'glass':
        for i in range(3):
            place(root, 'GlassHurricaneCandleHolder', (.235,.326,.264)[i],
                  ((i-1)*.187, (.026,.076,-.002)[i], .001), i*35)
    elif scene == 'machine':
        place(root, 'ChronographWatch', .397, (0, 0, .001), 35)
    elif scene == 'automotive':
        place(root, 'CarConcept', .637, (0, 0, 0), 90, ground=True)
    else:
        raise ValueError(scene)
