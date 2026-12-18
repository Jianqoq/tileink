"""Original metre-scale optical workshop. Rebuild with Blender in factory mode."""
from math import cos, sin, pi, tau
import bpy
from mathutils import Vector

materials = {}


def finish(name, color, metal=0., rough=.45, glass=False, spec=.5, ior=1.5):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    bsdf = m.node_tree.nodes.get('Principled BSDF')
    bsdf.inputs['Base Color'].default_value = (*color, 1)
    bsdf.inputs['Metallic'].default_value = metal
    bsdf.inputs['Roughness'].default_value = rough
    bsdf.inputs['Transmission Weight'].default_value = float(glass)
    bsdf.inputs['IOR'].default_value = ior
    bsdf.inputs['Specular IOR Level'].default_value = spec
    materials[name] = dict(color=color, metal=metal, rough=rough, glass=glass, spec=spec*2, ior=ior)
    return m


def part(name, material, bevel=0., smooth=False):
    obj = bpy.context.object
    obj.name = name
    obj.data.materials.append(material)
    if smooth:
        for p in obj.data.polygons:
            p.use_smooth = True
    if bevel:
        b = obj.modifiers.new("Edge breaks", 'BEVEL')
        b.width, b.segments, b.harden_normals = bevel, 4, True
        obj.modifiers.new("Face weighted normals", 'WEIGHTED_NORMAL')
    return obj


def block(name, pos, size, material, bevel=.001):
    bpy.ops.mesh.primitive_cube_add(size=1, location=pos)
    obj = bpy.context.object
    obj.dimensions = size
    bpy.ops.object.transform_apply(location=False, rotation=False, scale=True)
    return part(name, material, bevel)


def ball(pos, r, mat):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=80, ring_count=48, radius=r, location=pos)
    return part("Precision sphere", mat, smooth=True)


def spindle(name, pos, profile, mat, segments=128, vertical=True, bevel=.0003):
    # Profile runs counterclockwise in radius / height. A single vertex at
    # each pole keeps the double-wall carafe watertight across its base.
    verts, faces, uv, rings = [], [], [], []
    for r, z in profile:
        indices = []
        for i in range(segments if r else 1):
            indices.append(len(verts))
            a = tau*i/segments
            verts.append((r*cos(a),r*sin(a),z))
        rings.append(indices)
    for j, ring in enumerate(rings):
        nxt = rings[(j+1)%len(rings)]
        if len(nxt)==len(ring)==1:
            continue
        for i in range(segments):
            corners = [(ring,i,j),(ring,i+1,j),(nxt,i+1,j+1),(nxt,i,j+1)]
            if len(ring)==1:
                del corners[1]
            if len(nxt)==1:
                del corners[-1]
            faces.append(tuple(row[u%len(row)] for row,u,_ in corners))
            uv.extend((x/segments,y/len(rings)) for _,x,y in corners)
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    layer = mesh.uv_layers.new()
    for loop, xy in zip(layer.data, uv):
        loop.uv = xy
    obj = bpy.data.objects.new(name,mesh)
    bpy.context.collection.objects.link(obj)
    bpy.context.view_layer.objects.active = obj
    obj.location = pos
    if not vertical:
        obj.rotation_euler.x = pi/2
    part(name,mat,bevel,True)
    return obj


def ring(name,pos,ri,ro,z,h,mat,vertical=False,n=128,bevel=.0003):
    return spindle(name,pos,[(ri,z),(ro,z),(ro,z+h),(ri,z+h)],mat,n,vertical,bevel)


def ripple_tank():
    """A closed dielectric with a rippled top over a matte receiver."""
    water = finish('Water', (.992, .998, 1.), rough=.012, glass=True, ior=1.333)
    bed = finish('Ceramic', (.61, .68, .66), rough=.8, spec=.12)
    block('Receiver', (0, 0, .009), (.68, .43, .018), bed)
    nx, ny = 160, 100
    vertices, faces = [], []
    for j in range(ny+1):
        for i in range(nx+1):
            x, y = (i-nx/2)*.004, (j-ny/2)*.004
            z = .102 + .003*sin(63*x+44*y) + .0017*cos(88*y-24*x) + .0008*sin(102*x-75*y)
            vertices.append((x, y, z))
            if i and j:
                k = len(vertices)-1
                faces.append((k-nx-2, k-nx-1, k, k-1))
    # Keep a common rim between top and walls. Split normals only.
    rim = [*range(nx), *(j*(nx+1)+nx for j in range(ny)),
           *(ny*(nx+1)+i for i in range(nx,0,-1)), *(j*(nx+1) for j in range(ny,0,-1))]
    bottom = len(vertices)
    vertices.extend((*vertices[k][:2], .0181) for k in rim)
    for i, k in enumerate(rim):
        prev = (i-1) % len(rim)
        faces.append((rim[prev], bottom+prev, bottom+i, k))
    center = len(vertices)
    vertices.append((0, 0, .0181))
    faces.extend((center, bottom+(i+1)%len(rim), bottom+i) for i in range(len(rim)))
    mesh = bpy.data.meshes.new('Ripple tank')
    mesh.from_pydata(vertices, [], faces)
    obj = bpy.data.objects.new('Water', mesh)
    bpy.context.collection.objects.link(obj)
    obj.data.materials.append(water)
    for i in range(nx*ny):
        mesh.polygons[i].use_smooth = True


def build(scene='workshop', assets=None):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    materials.clear()
    steel = finish('316 satin', (.59,.63,.67),1,.235)
    mirror = finish('Chrome', (.78,.8,.82),1,.095)
    brass = finish('Anodised gold', (.84,.49,.155),1,.225)
    black = finish('Black oxide', (.038,.052,.065),.78,.35)
    wall = finish('Limestone', (.55,.50,.415),rough=.72, spec=0)
    blue = finish('Petrol enamel', (.019,.145,.176),rough=.245)
    white = finish('Glazed ivory', (.86,.815,.695),rough=.18)
    slate = finish('Basalt', (.085,.106,.121),rough=.44)
    floor = finish('Honed concrete', (.315,.302,.276),rough=.55)
    lacquer = finish('Cinnabar', (.53,.053,.016),rough=.23)
    glass = finish('Optical glass', (.997,1.,.999),rough=.015,glass=True)
    if scene == 'atrium':
        import architecture
        architecture.atrium()
        return materials
    # Architectural reveal, panel joints and a recessed brass skirting.
    block("Backing", (0,.525,.28),(2,.04,1.28),black)
    for i in range(-4,5):
        block("Stone pier",(i*.22,.492,.3),(.218,.027,1.24),wall,.00065)
    for i in range(26):
        x=.15+i*.017
        block("Acoustic fin",(x,.454,.3),(.009,.057,1.05),blue,.00085)
    for side in (-1,1):
        block("Window jamb",(.88*side,.08,.33),(.05,1.3,1.22),wall)
    block("Shadow reveal",(0,.445,.022),(2,.02,.044),black)
    block("Inlay",(0,.434,.034),(2,.003,.0017),brass,.0003)
    for i in range(-3,4):
        for j in range(-3,2):
            block("Stone tile",(i*.31,j*.31,-.014),(.309,.309,.028),floor,.00042)
    if assets:
        import imported
        imported.assemble(assets, 'interior' if scene == 'lounge' else scene)
        if scene == 'lounge':
            import architecture
            architecture.lounge()
        return materials
    if scene == 'water':
        ripple_tank()
        return materials
    if scene == 'interior':
        import industrial
        industrial.interior()
        return materials
    block("Display slab",(0,0,.013),(.74,.36,.026),slate,.004)
    block("Front brass seam",(0,-.1801,.010),(.72,.00035,.0016),brass,.00014)
    if scene != 'workshop':
        import industrial
        industrial.build(scene)
        return materials
    # Open bearing with separate races, retaining cage, rivets and seals.
    c=(-.084,.022,.17)
    block("Bearing saddle",(-.084,.022,.035),(.196,.115,.018),black,.003)
    for name,ri,ro,h,mat in [
        ("Outer race",.101,.126,.031,steel),("Inner race",.051,.073,.031,steel),
        ("Bore liner",.049,.051,.029,black),("Outer lip",.119,.121,.0315,black),
        ("Inside lip",.055,.056,.0315,black),("Seal",.103,.106,.0317,brass)]:
        ring(name,c,ri,ro,-h,2*h,mat,bevel=.00042)
    for i in range(18):
        a=tau*i/18
        x,z=c[0]+.087*cos(a),c[2]+.087*sin(a)
        ball((x,c[1]-.005,z),.014,mirror)
        a+=pi/18
        x,z=c[0]+.087*cos(a),c[2]+.087*sin(a)
        p=(x,c[1],z)
        part_obj=block("Cage bridge",p,(.026,.038,.0048),brass,.0008)
        part_obj.rotation_euler.y=-a
        ring("Socket head",p,.0014,.0034,.019,.0027,steel,n=24)
        ring("Hex insert",p,0,.00145,.019,.0016,black,n=6,bevel=.00012)
    for r in (.075,.098):
        ring("Cage rail",c,r,r+.0016,.016,.003,brass)
    # Hollow flint glass with a rolled mouth, shoulder and thick base.
    # Recess the glass into a seat with a narrow air gap. Coincident solids
    # make the first hit depend on triangle traversal order at the base.
    jar=(.142,.035,.02612)
    profile=[(0,0),(.041,0),(.047,.002),(.05,.006),(.051,.013),(.051,.122),
             (.0505,.128),(.048,.134),(.043,.139),(.029,.146),(.022,.152),
             (.020,.16),(.020,.199),(.023,.201),(.023,.207),(.022,.209),
             (.018,.209),(.017,.207),(.017,.157),(.02,.15),(.029,.142),
             (.041,.136),(.046,.13),(.047,.125),(.047,.016),(.044,.011),(0,.011)]
    spindle("Carafe",jar,profile,glass,bevel=0)
    for i in range(4):
        ring("Neck thread",jar,.0201,.021,.179+i*.004,.0015,brass,True)
    ring("Cap",jar,0,.024,.20915,.015,black,True,bevel=.0008)
    for i in range(36):
        a=tau*i/36
        block("Cap knurl",(.142+.024*cos(a),.035+.024*sin(a),.242),(.0013,.0013,.011),brass,.00035).rotation_euler.z=a
    for x,y,r,mat in [(-.283,-.045,.059,blue),(.265,.025,.069,white),(.05,-.092,.043,lacquer),(.212,-.095,.031,brass)]:
        ring("Sample mount",(x,y,.026),0,r*.68,0,.008,black,True)
        ring("Trim",(x,y,.026),0,r*.675,.006,.0014,brass,True)
        ball((x,y,.034+r),r,mat)
    return materials
