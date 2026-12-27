"""Deterministic Blender scenes shared by Cycles and the live Tileink bridge."""
import math
from pathlib import Path
from random import Random

import bpy
from mathutils import Matrix, Vector

import cases


def link(name, data):
    obj = bpy.data.objects.new(name, data)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def material(name, rgb, rough=.7, metal=0., glass=0., thin=0.):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    shader = mat.node_tree.nodes.get("Principled BSDF")
    inputs = shader.inputs
    inputs["Base Color"].default_value = (*rgb, 1.)
    inputs["Roughness"].default_value = rough
    inputs["Metallic"].default_value = metal
    inputs["Transmission Weight"].default_value = glass
    if thin:
        inputs["Thin Wall"].default_value = True
        inputs["Subsurface Weight"].default_value = thin
    return mat


def mesh(name, vertices, faces, mat):
    data = bpy.data.meshes.new(name)
    data.from_pydata(vertices, [], faces)
    data.materials.append(mat)
    data.update()
    return link(name, data)


def box(mat, center, size):
    x, y, z = center
    a, b, c = (v * .5 for v in size)
    pts = [(x + i*a, y + j*b, z + k*c) for k in (-1, 1)
           for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
    return mesh(mat.name, pts, [(0, 3, 2, 1), (4, 5, 6, 7),
                                (0, 1, 5, 4), (1, 2, 6, 5),
                                (2, 3, 7, 6), (3, 0, 4, 7)], mat)


def camera(eye, target):
    cam = link("Perspective", bpy.data.cameras.new("Perspective"))
    cam.location = eye
    cam.rotation_euler = (Vector(target) - Vector(eye)).to_track_quat("-Z", "Y").to_euler()
    cam.data.lens, cam.data.sensor_width = 36., 36.
    bpy.context.scene.camera = cam


def light(kind, energy, origin, toward):
    lamp = link(kind, bpy.data.lights.new(kind, kind))
    lamp.location = origin
    lamp.rotation_euler = Vector(toward).to_track_quat("-Z", "Y").to_euler()
    lamp.data.energy = energy
    if kind == "SUN":
        lamp.data.angle = 0.
    else:
        lamp.data.shape = "RECTANGLE"
        lamp.data.size, lamp.data.size_y = 2., 1.25
    return lamp


def wires():
    camera((0, -10, 0), (0, 0, 0))
    light("SUN", 1.7, (0, 0, 0), (.45, 1, -.8))
    box(material("Wall", (.63, .48, .26)), (4, 2, 0), (8, .2, 8))
    bronze = material("Wire", (.058, .041, .013))
    verts, faces = [], []
    # The plane at depth 10 is exactly 10 world units across.
    px = 10. / 1920
    for i, width in enumerate((.35, .65, 1.25, 2.5)):
        for j in range(145):
            x, z = (-936 + j*13) * px, (486 - i*252) * px
            dx, dz = (7 + (j % 12)*3)*px, -211*px
            n = len(verts)
            verts.extend([(x + u*width*px + t*dx, 0., z + t*dz)
                          for u, t in ((0, 0), (0, 1), (1, 1), (1, 0))])
            faces.append(tuple(range(n, n+4)))
    mesh("Wires", verts, faces, bronze)


def grove():
    camera((0, -10, 0), (0, 0, 0))
    light("SUN", 3.4, (0, 0, 0), (.55, .6, -1))
    box(material("Hillside", (.07, .09, .062)), (0, 5, -3), (20, .1, 6.8))
    rng = Random(182)
    for i in range(5):
        leaf = material(f"Leaves {i}", (.024 + .012*i, .14 + .034*i, .021), .63, thin=.33)
        verts, faces = [], []
        for _ in range(44):
            x, y, z = rng.uniform(-5.2, 5.2), 2.8-i*.95, rng.uniform(-2.5, 2.3)
            for _ in range(130):
                center = Vector((x + rng.gauss(0., .56), y + rng.gauss(0., .2),
                                 z + rng.gauss(0., .36)))
                length = rng.uniform(.015, .094) * (.4 + i*.23)
                axis = Vector((rng.uniform(-1., 1.), rng.uniform(-1., 1.),
                               rng.uniform(-.35, 1.))).normalized()*length
                side = Vector((axis.z, rng.uniform(-.2, .2)*length, -axis.x))*.34
                start = len(verts)
                verts.extend((center-axis, center-side, center+axis, center+side))
                faces.extend(((start, start+1, start+2), (start+2, start+3, start)))
        mesh(f"Crown {i}", verts, faces, leaf)


def courtyard():
    camera((0, -9.5, 3.55), (0, 1., 1.45))
    light("SUN", 4.2, (0, 0, 0), (.67, .32, -1))
    floor = material("Stone", (.49, .44, .36), .82)
    clay = material("Terra cotta", (.38, .067, .021))
    gold = material("Gold", (.87, .48, .12), .16, 1.)
    box(floor, (0, .5, -.12), (14, 15, .20))
    box(material("Glossy basin", (.09, .17, .18), .08, .78), (0, -.35, 0), (4, 7.5, .038))
    for i in range(-20, 21):
        box(clay, (i*.32, 5.85, 2.), (.311, .24, 4.))
    for sign in (-1, 1):
        for j in range(5):
            box(clay, (sign*2.88, 1.7*j-2.35, 1.49), (.41, .42, 3.))
            box(floor, (sign*2.88, 1.7*j-2.35, .1), (.6, .65, .22))
        box(floor, (sign*2.88, 1, 3.12), (.74, 8, .33))
    for j in range(8):
        box(floor, (0, 2.85+j*.33, j*.1), (3., .33, .2))
    box(floor, (0, .65, .22), (1.9, 1.9, .45))
    for i in range(10):
        bpy.ops.mesh.primitive_torus_add(major_segments=128, minor_segments=12,
                                        major_radius=1.06, minor_radius=.022,
                                        location=(0, .65, 1.53),
                                        rotation=(math.pi/2, 0, math.pi*i/10))
        bpy.context.object.data.materials.append(gold)


def smooth_sphere(mat, x):
    # The UV sphere operator can return the same faces in different orders.
    # Sort vertices and faces before Blender sums smooth normals. Preserve
    # each face's winding and first corner for identical triangulation.
    bpy.ops.mesh.primitive_uv_sphere_add(segments=96, ring_count=48,
                                        radius=1.1, location=(x, 0, 1.1), calc_uvs=False)
    data = bpy.context.object.data
    coords = [tuple(v.co) for v in data.vertices]
    order = sorted(range(len(coords)), key=coords.__getitem__)
    ids = {old: new for new, old in enumerate(order)}
    faces = sorted(tuple(ids[i] for i in poly.vertices) for poly in data.polygons)
    data.clear_geometry()
    data.from_pydata([coords[i] for i in order], [], faces, shade_flat=False)
    data.materials.append(mat)
    data.update()


def studio():
    camera((0, -8., 2.35), (0, .5, 1.42))
    light("AREA", 390, (-2, -2, 5.5), (.35, .3, -1))
    light("AREA", 210, (3, .5, 4), (-.7, -.15, -1))
    ivory = material("Ivory", (.66, .62, .59))
    blue = material("Ink", (.02, .084, .15))
    box(ivory, (0, 0, -.1), (16, 18, .2))
    box(blue, (0, 3.5, 2.6), (15, .4, 6))
    for j in range(-38, 39):
        box(ivory, (j*.14, 3.25, 2.5), (.012 + .007*(j % 6), .04, 5.))
    materials = [material("Glass", (.99, .99, .99), .035, glass=1.),
                 material("Chrome", (.78, .8, .82), .11, 1.),
                 material("Satin", (.54, .062, .035), .31)]
    for i, mat in enumerate(materials):
        smooth_sphere(mat, -2.36+i*2.36)


def branch_mesh(vertices, faces, start, axis, radius):
    ring = len(vertices)
    a = axis.orthogonal().normalized()*radius
    b = axis.normalized().cross(a)
    for j in range(6):
        phi = j*math.tau/6.
        offset = a*math.cos(phi) + b*math.sin(phi)
        vertices.extend((start+offset, start+axis+.32*offset))
        u, v = ring+2*j, ring+2*((j+1) % 6)
        faces.append((u, v, v+1, u+1))
    faces.append(tuple(range(ring+1, ring+12, 2)))


def thicket():
    # A small layered forest, with mesh crowns and alpha-tested understory.
    # Seed and full geometry are identical for both renderers.
    import numpy as np
    camera((0, -7., 2.8), (0, 4., 3.6))
    light("SUN", 4.1, (0, 0, 0), (.7, -.6, -1))
    bark = material("Bark", (.107, .047, .021), .91)
    box(material("Soil", (.139, .101, .042)), (0, 13, -.1), (50, 40, .2))
    rng = Random(407)
    oak = material("Oak", (.058, .195, .023), .55, thin=.34)
    lime = material("Lime", (.102, .246, .038), .72, thin=.29)
    wood = ([], [])
    crowns = [([], []), ([], [])]
    for i in range(60):
        row = i // 10
        x, y = (i % 10-4.5)*2.3 + rng.uniform(-.65, .65), row*3.1 + rng.uniform(1., 2.5)
        height = rng.uniform(3.9, 6.2) + row*.35
        branch_mesh(*wood, Vector((x, y, 0.)), Vector((0., 0., height)), .16)
        verts, faces = crowns[i % 2]
        for j in range(28):
            a = j*2.399963
            start = Vector((x, y, height*(.44+.017*j)))
            branch = Vector((math.cos(a), math.sin(a), .4)) * rng.uniform(.6, 1.65)
            branch_mesh(*wood, start, branch, .038)
            for _ in range(138):
                p = start + rng.uniform(.48, 1.23)*branch
                p += Vector((rng.gauss(0., .32), rng.gauss(0., .32), rng.gauss(0., .21)))
                t = rng.uniform(0., math.tau)
                u = Vector((math.cos(t), math.sin(t), rng.uniform(-.85, .55))) * rng.uniform(.05, .115)
                v = Vector((-u.y, u.x, rng.uniform(-.1, .1))) * .51
                n = len(verts)
                verts.extend((p-u, p-v, p+u, p+v))
                faces.append((n, n+1, n+2, n+3))
    mesh("Branches", *wood, bark)
    for (verts, faces), mat in zip(crowns, (oak, lime)):
        mesh(mat.name, verts, faces, mat)
    fern = material("Groundcover", (1., 1., 1.))
    graph = fern.node_tree
    tex = graph.nodes.new("ShaderNodeTexImage")
    tex.image = bpy.data.images.new("Frond mask", 128, 128, alpha=True, float_buffer=True)
    tex.image.alpha_mode = "CHANNEL_PACKED"
    y, x = np.mgrid[-1:1:128j, -1:1:128j]
    leaf = (np.abs(x) < .022) | ((np.abs(x) < .8*(1.-y*y)) &
                                (np.sin((y-.32*np.abs(x))*33.) > -.18))
    rgba = np.empty((128, 128, 4), np.float32)
    rgba[:, :, :3] = [.082, .221, .026]
    rgba[:, :, 3] = leaf
    tex.image.pixels.foreach_set(rgba.ravel())
    tex.image.update()
    mask = graph.nodes.new("ShaderNodeMath")
    mask.operation = "ROUND"
    inputs = graph.nodes.get("Principled BSDF").inputs
    graph.links.new(tex.outputs["Color"], inputs["Base Color"])
    graph.links.new(tex.outputs["Alpha"], mask.inputs[0])
    graph.links.new(mask.outputs[0], inputs["Alpha"])
    verts, faces = [], []
    for _ in range(620):
        x, y = rng.uniform(-7., 7.), rng.uniform(2., 15.)
        p, u = Vector((x, y, 0.)), Vector((.25, 0., 0.))
        v = Vector((rng.uniform(-.4, .4), .15, rng.uniform(.5, 1.8)))
        n = len(verts)
        verts.extend((p-u, p+u, p+u+v, p-u+v))
        faces.append((n, n+1, n+2, n+3))
    fern_mesh = mesh("Ferns", verts, faces, fern).data
    uv = fern_mesh.uv_layers.new()
    uv.data.foreach_set("uv", np.tile(np.array([0, 0, 1, 0, 1, 1, 0, 1], "f"), len(faces)))


def sign():
    # A small, many-triangle downlight illuminates a matte sign at grazing
    # incidence. Nearby bright panels compete for samples. Keep the visible
    # emitter and the light pool on the non-emissive wall in separate ROIs.
    camera((0, -10, 0), (0, 0, 0))
    bpy.context.scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = .015
    paint = material("Paint", (.029, .064, .036), rough=.46)
    paint.node_tree.nodes["Principled BSDF"].inputs["Specular IOR Level"].default_value = .05
    box(paint, (0, .05, 0), (5.2, .1, 1.6))
    lamp = material("Downlight", (.01, .01, .01))
    shader = lamp.node_tree.nodes["Principled BSDF"].inputs
    shader["Emission Color"].default_value = (1., 1., 1., 1.)
    shader["Emission Strength"].default_value = 40.
    verts, faces = [], []
    for center in (-1.8, -.9, 0., .9, 1.8):
        start = len(verts)
        for j in range(9):
            v = .01 * (j - 4)
            for i in range(9):
                verts.append((center + .013 * (i - 4), -.09 - v, .44 - .22 * v))
                if i < 8 and j < 8:
                    n = start + j * 9 + i
                    faces.extend([(n, n + 1, n + 10), (n, n + 10, n + 9)])
    mesh("Lamps", verts, faces, lamp)
    # Bright shop windows on either side of the board face the viewer.
    for x in (-3.8, 3.8):
        mesh("Window", [(x + u, 0., v) for u, v in
                        ((-1., -1.5), (1., -1.5), (1., 1.5), (-1., 1.5))], [(0, 1, 2, 3)], lamp)


def relight():
    # The sign changes lighting twice. The narrow slats against a constant
    # panel above it expose unrelated loss of reconstruction history.
    sign()
    lamps = bpy.context.scene.objects["Lamps"]
    lamps.data.materials[0] = lamps.data.materials[0].copy()
    lamp = lamps.data.materials[0].node_tree.nodes["Principled BSDF"].inputs
    lamp["Emission Color"].default_value = (1., .68, .32, 1.)
    # Author a real on/off curve. Its two values are the same as the two
    # static lighting states used for the 4096 SPP references.
    power = lamp["Emission Strength"]
    for frame, value in ((10, 0.), (11, 40.), (22, 40.), (23, 0.)):
        power.default_value = value
        power.keyframe_insert(data_path="default_value", frame=frame)
    back = material("Rail backing", (.035, .04, .055))
    shader = back.node_tree.nodes["Principled BSDF"].inputs
    shader["Emission Color"].default_value = (.45, .65, .85, 1.)
    shader["Emission Strength"].default_value = 1.
    box(back, (1.72, .065, 1.5), (1.6, .05, .9))
    rail = material("Railing", (.02, .02, .025), rough=.35, metal=.75)
    for i in range(37):
        bar = box(rail, (1.015 + .039*i, -.05, 1.5), (.004 + .002*(i % 4), .02, .85))
        bar.rotation_euler.y = .045


def housing():
    # A finite emitter grazing a painted fascia casts the housing's shadow
    # to the right. Neither of the two paint probes includes the housing.
    camera((0, -10, 0), (0, 0, 0))
    bpy.context.scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = .012
    paint = material("Enamel", (.069, .092, .026), rough=.26)
    box(paint, (0, .05, 0), (4., .1, 1.6))
    shell = material("Metal housing", (.09, .068, .05), rough=.36, metal=.75)
    box(shell, (0, -.08, .12), (.13, .055, .08))
    box(shell, (0, -.025, .12), (.035, .055, .035))
    bulb = material("Side light", (.7, .6, .2))
    shader = bulb.node_tree.nodes["Principled BSDF"].inputs
    shader["Emission Color"].default_value = (.94, 1., .004, 1.)
    shader["Emission Strength"].default_value = 10.
    box(bulb, (-.8, -.45, .16), (.086, .086, .086))


def fixture_side():
    # Look across the fixture. Its right side and support face away from
    # the yellow-green emitter even though the front and wall receive it.
    camera((6, -8.18, 0), (0, -.18, 0))
    bpy.context.scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = .012
    box(material("Enamel", (.069, .092, .026), rough=.26), (0, .05, 0), (4., .1, 1.6))
    housing = box(material("Dark paint", (.05, .04, .039), rough=.4), (0, -.18, .1), (.14, .104, .1))
    support = box(material("Support", (.3, .29, .29), rough=.32, metal=.98),
                  (.046, -.064, .1), (.035, .128, .035))
    for name, color, power, center, size in (
            ("White panel", (1., .97, .92), 20., (0, -.233, .1), (.108, .002, .068)),
            ("Side light", (.94, 1., .004), 10., (-.86, -.53, .1), (.086, .086, .086))):
        lamp = material(name, (.01, .01, .01))
        inputs = lamp.node_tree.nodes["Principled BSDF"].inputs
        inputs["Emission Color"].default_value = (*color, 1.)
        inputs["Emission Strength"].default_value = power
        box(lamp, center, size)
    return housing, support


def fixture_normal():
    # Same camera and silhouette, now with subpixel ridges on glossy paint
    # and metal. Opposite slopes average to the unperturbed normal.
    objects = fixture_side()
    image = bpy.data.images.new("Fine ridges", width=128, height=128, alpha=False)
    image.colorspace_settings.name = "Non-Color"
    slope = .42
    blue = .5 + .5 * math.sqrt(1 - slope*slope)
    image.pixels[:] = [c for y in range(128) for x in range(128)
                       for c in (.5 + (.5 if (x + y) % 2 else -.5)*slope, .5, blue, 1.)]
    image.update()
    for obj in objects:
        uv = obj.data.uv_layers.new()
        for face in obj.data.polygons:
            for loop, coord in zip(face.loop_indices, ((0, 0), (1, 0), (1, 1), (0, 1)), strict=True):
                uv.data[loop].uv = coord
        tree = obj.active_material.node_tree
        bsdf = tree.nodes["Principled BSDF"]
        bsdf.inputs["Roughness"].default_value = .15
        tex = tree.nodes.new("ShaderNodeTexImage")
        tex.image = image
        normal = tree.nodes.new("ShaderNodeNormalMap")
        tree.links.new(tex.outputs["Color"], normal.inputs["Color"])
        tree.links.new(normal.outputs["Normal"], bsdf.inputs["Normal"])


def glazing():
    """Clear parallel interfaces against dark interiors and reflected bright sky."""
    camera((0., -5., 1.5), (0., 0., 1.5))
    frame = material("Window frame", (.065, .045, .02), rough=.38)
    wall = material("Dark wall", (.012, .009, .008))
    stripe = material("Interior trim", (.52, .29, .09), rough=.42)
    glass = material("Clear pane", (1., 1., 1.), rough=0., glass=1.)
    box(wall, (0., 1.6, 1.5), (8., .12, 4.))
    for x in (-1.8, -.5, .5, 1.8):
        box(stripe, (x, 1., 1.5), (.035, .16, 3.))
    for x in (-1.21, 1.21):
        box(glass, (x, 0., 1.5), (2.38, .018, 2.64))
    # A second pane on only one side keeps transmission and multiple
    # reflection choices distinguishable. Neither pane is emissive.
    box(glass, (1.21, .12, 1.5), (2.38, .018, 2.64))
    for x in (-2.41, 0., 2.41):
        box(frame, (x, 0., 1.5), (.06, .35, 2.76))
    for z in (.16, 2.84):
        box(frame, (0., 0., z), (4.88, .35, .06))
    # The uprights and rail are behind the camera. They can only appear
    # in reflections, including the unbroken highlights between them.
    for x in (-3.6, -2.3, -.45, 1.25, 1.5, 4.):
        box(frame, (x, -6., 1.5), (.09, .14, 6.))
    box(frame, (0., -6., 1.), (11., .14, .08))
    light("SUN", 1.5, (1., -.7, 4.), (-.15, .5, -1.))


def window_pan():
    """A moving view of near fabric and a distant grille in the same pane."""
    camera((0., -5., 1.5), (0., 0., 1.5))
    glass = material("Clear sheet", (1., 1., 1.), rough=0., glass=1.)
    glass.node_tree.nodes["Principled BSDF"].inputs["Thin Wall"].default_value = True
    mesh("Pane", [(-2.14, 0., .35), (2.14, 0., .35), (2.14, 0., 2.65),
                  (-2.14, 0., 2.65)], [(0, 1, 2, 3)], glass)
    frame = material("Matte frame", (.04, .025, .015))
    for x in (-2.14, 2.14):
        box(frame, (x, 0., 1.5), (.06, .08, 2.4))
    shade = material("Folded shade", (.24, .19, .12))
    rib = material("Pleat", (.12, .085, .05))
    box(shade, (0., .42, 1.5), (6., .02, 4.))
    for i in range(-33, 34):
        box(rib, (i*.072, .39, 1.5), (.013, .035, 4.))
    # Only the lower half sees the luminous panel and its silhouettes.
    # Neither the panel nor the slats can be seen directly by the camera.
    panel = material("Softbox", (.65, .68, .74))
    inputs = panel.node_tree.nodes["Principled BSDF"].inputs
    inputs["Emission Color"].default_value = (.85, .92, 1., 1.)
    inputs["Emission Strength"].default_value = 4.
    box(panel, (0., -9., -.5), (16., .08, 4.))
    for i in range(-12, 13):
        box(frame, (i*.47, -8., -.5), (.055, .07, 4.))
    light("SUN", 1.5, (1., 1., 4.), (.25, .6, -.7))


def glass_gallery(far=False):
    from glass_gallery import build
    camera((0., -38.8 if far else -7.4, 1.6), (0., 0., 1.6))
    build()


def mirror_pan(*, luminous=False):
    """A planar mirror, fixed marks and two reflected depths during a lateral move."""
    camera((0., -5., 1.5), (0., 0., 1.5))
    metal = material("Polished metal", (.82, .81, .79), rough=0., metal=1.)
    # Guide hints are renderer metadata. The same optical surface is used in Cycles.
    if hasattr(metal, "tileink_guides"):
        metal.tileink_guides.dominant = "Surface"
        metal.tileink_guides.block_motion = "AutoLow"
    dark = material("Dark rails", (.018, .022, .028))
    paint = material("Panel", (.8, .69, .5))
    mark = material("Surface ink", (.87, .035, .42))
    box(dark, (0., .07, 1.5), (4.5, .10, 2.49))
    panel = box(metal, (0., .01, 1.5), (4.28, .02, 2.30))
    if luminous:
        # The same BSDF and UV island contain dark gaps, single-channel ink
        # and overlapping reflection. Separate geometry cannot reproduce this.
        import numpy as np
        uv = panel.data.uv_layers.new()
        for loop in panel.data.polygons[2].loop_indices:
            x, _, z = panel.data.vertices[panel.data.loops[loop].vertex_index].co
            uv.data[loop].uv = (x / 4.28 + .5, (z-1.5) / 2.30 + .5)
        image = bpy.data.images.new("Luminous arcs", width=1024, height=512, float_buffer=True)
        image.colorspace_settings.name = "Non-Color"
        y, x = np.mgrid[:512, :1024]
        radius = np.hypot((x-511.5)*4.28/1024, (y-155.5)*2.30/512)
        rgba = np.zeros((512, 1024, 4), np.float32)
        rgba[:, :, 3] = 1.
        for i, rgb in enumerate(((0., 0., 1.), (0., 1., 0.), (1., .25, 0.), (1., 0., .5))):
            rgba[(y >= 156) & (abs(radius-(.39+i*.10)) < .036), :3] = rgb
        image.pixels.foreach_set(rgba.ravel())
        image.update()
        tree = metal.node_tree
        tex = tree.nodes.new("ShaderNodeTexImage")
        tex.image = image
        inputs = tree.nodes["Principled BSDF"].inputs
        tree.links.new(tex.outputs["Color"], inputs["Emission Color"])
        inputs["Emission Strength"].default_value = 1.5
    for x in (-.55, -.23, .16, .52):
        box(mark, (x, -.004, 2.19), (.065, .008, .32))
    # All of these lie behind the eye and are visible only via reflection.
    box(paint, (0., -11., 1.5), (20., .2, 12.))
    for i in range(-4, 5):
        box(dark, (i*.78, -10., 1.5), (.09, .08, 8.))
        box(dark, (i*.79+.21, -6., 1.5), (.033, .06, 1.42))
    box(dark, (0., -6., .85), (9., .06, .04))
    light("SUN", 2., (-3., -6., 5.), (.3, -1., -.7))


def glossy_pair(*, closeup=False, spherical=False):
    """Two finite sources reflected first by a sphere and then by a rough ring."""
    if closeup:
        # Look up at the faint streak inside the upper arc. The bright
        # reflection on the outside of the ring is a separate control.
        camera((.826, -1.1975, 1.4815), (.2795834, -.43356794, 1.82477353))
    else:
        camera((2.3, -7.6, 3.45), (0., 0., 1.55))
    scene = bpy.context.scene
    scene.camera.data.sensor_fit = "VERTICAL"
    scene.camera.data.lens = scene.camera.data.sensor_height / (2 * math.tan(.59 / 2))
    bg = scene.world.node_tree.nodes["Background"]
    bg.inputs["Color"].default_value = (.22, .24, .265, 1.)
    for xyz, rgb, width, radius in (((-3, -2, 5.7), (175, 152, 129), 1.15, .65),
                                    ((3, -1, 3.4), (24, 32, 43), .76, .43)):
        if spherical:
            lamp = link("Sphere", bpy.data.lights.new("Sphere", "POINT"))
            lamp.location = xyz
            lamp.data.shadow_soft_size = radius
            lamp.data.color = tuple(v/max(rgb) for v in rgb)
            lamp.data.energy = 4 * math.pi * max(rgb)
            continue
        lamp = link("Softbox", bpy.data.lights.new("Softbox", "AREA"))
        lamp.location = xyz
        lamp.rotation_euler = (Vector((.55, -.54, .88))-lamp.location).to_track_quat("-Z", "Y").to_euler()
        lamp.data.shape, lamp.data.size = "SQUARE", width
        lamp.data.color = tuple(v/max(rgb) for v in rgb)
        lamp.data.energy = math.pi * max(rgb)
    neutral = material("Studio", (.44, .48, .47), .4)
    box(neutral, (0, 0, .315), (20, 20, .2))
    box(neutral, (0, 3.7, 4), (20, .3, 8))
    for i in range(42):
        box(neutral, (-6 + .18*i, 3.475, 3.5), (.11, .2, 7))
    # Fixed vertex and face order avoids changes in the smooth normals.
    verts, faces = [], []
    for i in range(120):
        a = math.tau*i/120
        for j in range(40):
            b = math.tau*j/40
            radius = 1.1 + .325*math.cos(b)
            verts.append((.2 + radius*math.cos(a), .38 - .325*math.sin(b),
                          1.839 + radius*math.sin(a)))
            k, n = i*40, (i+1)%120*40
            m = (j+1)%40
            faces.append((k+j, n+j, n+m, k+m))
    ring = mesh("Glossy ring", verts, faces, material("Jade", (.028, .28, .215), .2, .3))
    for poly in ring.data.polygons:
        poly.use_smooth = True
    for mat, center, radius in ((material("Metal", (.98, .56, .215), .15, 1.), (.55, -.54, .88), .465),
                                (material("Ivory", (.85, .79, .7), .34), (-.82, -.48, 1.045), .63)):
        smooth_sphere(mat, 0.)
        sphere = bpy.context.object
        sphere.location, sphere.scale = center, (radius/1.1,)*3


def covered():
    # The luminaires stay visible to the camera. A clear closed cover
    # intercepts the path from each luminous patch to the painted wall.
    sign()
    cover = material("Protective glass", (1., 1., 1.), rough=0., glass=1.)
    for x in (-1.8, -.9, 0., .9, 1.8):
        box(cover, (x, -.106, .405), (.22, .21, .002))


BUILD = dict(wires=wires, grove=grove, courtyard=courtyard, studio=studio, thicket=thicket,
             window_pan=window_pan, window_drift=window_pan,
             glass_gallery=glass_gallery, glass_distance=lambda: glass_gallery(True),
             sign=sign, glazing=glazing, covered=covered, housing=housing, fixture_side=fixture_side,
             fixture_normal=fixture_normal, relight=relight, mirror_pan=mirror_pan,
             mirror_ink=lambda: mirror_pan(luminous=True), glossy_pair=glossy_pair,
             glossy_arc=lambda: glossy_pair(closeup=True),
             point_pair=lambda: glossy_pair(spherical=True),
             point_arc=lambda: glossy_pair(closeup=True, spherical=True))


def create(name):
    if name == "automotive":
        # Append a self-contained scene without opening another main file
        # or resetting the registered Tileink extension and its workers.
        path = Path(__file__).with_name("automotive.blend")
        with bpy.data.libraries.load(str(path), link=False) as (_, dest):
            dest.scenes = ["Automotive"]
        scene = dest.scenes[0]
        bpy.context.window.scene = scene
        scene.camera["reference_matrix"] = [list(row) for row in scene.camera.matrix_world]
        bpy.context.view_layer.update()
        return scene
    scene = bpy.context.scene
    for obj in list(scene.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    scene.world = bpy.data.worlds.new("Sky")
    scene.world.use_nodes = True
    bg = scene.world.node_tree.nodes.get("Background")
    bg.inputs["Color"].default_value = (.34, .46, .65, 1.)
    bg.inputs["Strength"].default_value = .12 if name == "studio" else 1.
    BUILD[name]()
    bpy.context.view_layer.update()
    return scene


def pose(name, frame):
    # Frame 24 is the canonical pose. A pan ends there, then the camera
    # stops. The front layer in the grove subsequently reveals the rear.
    offset = cases.pose_id(name, frame) - 24
    if name == "relight":
        bpy.context.scene.frame_set(frame)
        lamp = bpy.context.scene.objects["Lamps"].data.materials[0]
        power = lamp.node_tree.nodes["Principled BSDF"].inputs["Emission Strength"]
        if power.default_value != (40. if cases.pose_id(name, frame) == 11 else 0.):
            raise ValueError(f"Unexpected lamp power in frame {frame}")
    if name == "automotive":
        # Orbit the origin until the reference pose, then keep the
        # camera fixed. Only the first settled frame and frame 30 score.
        camera = bpy.context.scene.camera
        angle = math.radians(.15 * min(frame-24, 0))
        camera.matrix_world = Matrix.Rotation(angle, 4, 'Z') @ Matrix(camera["reference_matrix"])
    if name == "courtyard":
        bpy.context.scene.camera.location.x = offset*.018
    if name in ("mirror_pan", "mirror_ink"):
        bpy.context.scene.camera.location.x = offset*.035
    if name in ("window_pan", "window_drift"):
        bpy.context.scene.camera.location.x = offset*(.009 if name == "window_pan" else .00225)
    if name in ("glass_gallery", "glass_distance"):
        # Match the image speed of the frames while changing angular size.
        bpy.context.scene.camera.location.x = offset*(38.8 if name == "glass_distance" else 7.4)/320
    if name == "grove":
        bpy.data.objects["Crown 4"].location.x = offset*.066
    bpy.context.view_layer.update()
