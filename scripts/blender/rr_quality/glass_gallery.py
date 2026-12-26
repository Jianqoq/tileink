"""Three ceramic displays in front of a reflected clerestory. No external assets."""
import math

from scenes import box, light, material, mesh


def luminous(name, color, watts):
    mat = material(name, color)
    inputs = mat.node_tree.nodes["Principled BSDF"].inputs
    inputs["Emission Color"].default_value = (*color, 1.)
    inputs["Emission Strength"].default_value = watts
    return mat


def turned(mat, center, profile, vertical=True):
    """Revolve a radius/height profile about Z, or about -Y for wall fittings."""
    x, y, z = center
    verts, faces = [], []
    steps = 96
    for row, (radius, h) in enumerate(profile):
        for i in range(steps):
            angle = math.tau*i/steps
            a, b = radius*math.cos(angle), radius*math.sin(angle)
            verts.append((x+a, y+b, z+h) if vertical else (x+a, y-h, z+b))
            if row:
                j = row*steps+i
                k = row*steps+(i+1)%steps
                faces.append((j-steps, k-steps, k, j))
    obj = mesh(mat.name, verts, faces, mat)
    for poly in obj.data.polygons:
        poly.use_smooth = True


def build():
    teal = material("Petrol lacquer", (.013, .072, .083), .36)
    ribs = material("Verdigris", (.038, .175, .16), .33, .22)
    brass = material("Brushed bronze", (.76, .41, .135), .25, .87)
    slate = material("Blue slate", (.032, .043, .068), .37)
    trim = material("Blackened steel", (.016, .022, .03), .32, .52)
    stone = material("Limestone", (.56, .47, .34), .63)
    gold = luminous("Amber reveal", (1., .52, .18), 3.)
    glazes = [material(name, rgb, .21) for name, rgb in (
        ("Persimmon", (.64, .115, .035)), ("Porcelain", (.81, .68, .48)),
        ("Lagoon", (.026, .39, .33)))]

    box(slate, (0, -21, -.1), (100, 66, .2))
    box(teal, (0, 1.35, 2.), (92, .12, 26))
    for z, height, depth, mat in ((.135, .27, .42, trim), (.29, .055, .53, stone),
                                  (.33, .024, .56, brass), (2.91, .07, .29, brass),
                                  (3.08, .26, .48, trim), (3.22, .025, .51, brass)):
        box(mat, (0, .04, z), (6.74, depth, height))
    for side in (-1, 1):
        box(slate, (side*13.33, .48, 2.), (20, 1., 21))
        for i in range(1, 27):
            box(trim, (side*(3.33+i*.175), -.034, 2.2), (.035, .038, 4.4))
    for x in (-3.3, -1.1, 1.1, 3.3):
        box(trim, (x, .45, 1.6), (.12, 1.1, 2.69))
        box(brass, (x, -.107, 1.6), (.034, .018, 2.55))
    for index, rough in enumerate((.025, .055, .105)):
        x = 2.2*(index-1)
        pane = material(f"Glass {rough:.3f}", (.99, .996, 1.), rough, glass=1.)
        pane.node_tree.nodes["Principled BSDF"].inputs["Thin Wall"].default_value = True
        mesh(pane.name, [(x-1.05, 0, .31), (x+1.05, 0, .31),
                         (x+1.05, 0, 2.91), (x-1.05, 0, 2.91)], [(0, 1, 2, 3)], pane)
        box(stone, (x, .67, .29), (2.12, 1.31, .1))
        box(teal, (x, .67, 2.94), (2.12, 1.31, .1))
        for j in range(-16, 17):
            box(ribs, (x+j*.063, 1.254, 1.6), (.022, .046, 2.58))
        for side in (-1, 1):
            box(gold, (x+side*1.019, .24, 1.6), (.012, .023, 2.54))
        turned(brass, (x, 1.15, 1.74),
               [(.78, 0), (.797, 0), (.797, .022), (.78, .022), (.78, 0)], False)
        turned(gold, (x, 1.15, 1.74), [(.757, .022), (.751, .022)], False)
        for z, radius, height, mat in ((.34, .55, .055, brass), (.395, .526, .22, slate),
                                        (.615, .528, .016, brass), (.631, .518, .032, stone)):
            turned(mat, (x, .62, z), [(radius, 0.), (radius, height-.002),
                                     (radius-.002, height), (.0001, height)])
        # A continuous curved outline and an inset lip catch different highlights.
        radius = (.383, .43, .355)[index]
        height = (1.45, 1.22, 1.54)[index]
        profile = []
        for k in range(61):
            t = k/60
            shoulder = .5+.5*math.cos(math.pi*min(1., abs(t-.39)/(.45 if t<.39 else .42)))
            profile.append((radius*(.32+.68*shoulder+.12*(1.-t)**8), height*t))
        rim = profile[-1][0]
        profile.extend([(rim-.018, height), (rim-.018, height-.16), (.001, height-.18)])
        turned(glazes[index], (x, .62, .663), profile)
        turned(brass, (x, .62, .663+height), [(rim+.003, -.038), (rim+.003, .002),
                                             (rim-.018, .002)])
        key = light("AREA", 28., (x-.38, .35, 2.82), (0., 0., -1.))
        key.data.size, key.data.size_y = .52, .28
        box(brass, (x-.38, .35, 2.86), (.58, .34, .06))

    # The street facade is behind both cameras, only visible in reflection.
    sky = luminous("Cool skylight", (.52, .77, 1.), 2.65)
    sun = luminous("Lit panes", (1., .57, .21), 5.)
    box(sky, (0., -52., 7.), (84., .14, 22.))
    for i in range(-19, 20):
        box(trim, (i*1.76, -51.4, 6.), (.23 if i%4 else .58, .6, 24.))
        if i%3 == 1:
            box(sun, (i*1.76+.86, -51.65, 5.6), (1.51, .05, 3.1))
    for z in (1., 1.32, 3.94, 7.24, 7.62, 9.8, 12.75):
        box(trim, (0., -50.85, z), (76., .23, .16))
    light("SUN", .6, (0, -4, 7), (.48, .24, -1.))
