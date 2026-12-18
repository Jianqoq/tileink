"""Architectural daylight and furnished interior sets for the native sweeps."""
from math import pi

import bpy
from workshop import block, finish, ring, spindle


def atrium():
    # Leave open slots to the sky. The same distant radiance should drive
    # camera misses, deeply shaded arcades and the polished sculpture.
    stone, metal, dark, floor = [bpy.data.materials[n] for n in
                                 ('Limestone', 'Anodised gold', 'Black oxide', 'Honed concrete')]
    clay = finish('Terracotta', (.47, .121, .049), rough=.72)
    pool = finish('Polished slate', (.021, .057, .059), .38, .092)
    block('Plaza', (0, 0, -.055), (3.6, 5, .1), floor)
    for i in range(-4, 5):
        for j in range(-6, 5):
            if abs(i) > 1 or abs(j) > 2:
                block('Paver', (.35*i, .35*j, -.0025), (.348, .348, .005), stone, .0006)
    block('Reflecting basin', (0, 0, -.003), (1.049, 1.749, .004), pool)
    for side in (-1, 1):
        x = side*.76
        for j in range(-3, 4):
            y = j*.41
            block('Pier', (x, y, .48), (.088, .12, .96), clay, .003)
            for z in (.025, .91):
                block('Capital', (x, y, z), (.115, .15, .05), stone)
            for k in range(7):
                block('Screen', (side*1.02, y+.028+.05*k, .46), (.048,.012,.92), dark)
        block('Beam', (x, 0, .966), (.25, 2.84, .12), stone)
        block('Coping', (x, 0, 1.04), (.29, 2.86, .027), clay)
        for i in range(12):
            block('Stair', (side*.39, .86+.053*i, .016*i), (.25,.053,.032*(i+1)), stone)
    for j in range(22):
        block('Brise soleil', (0, -1.26+.12*j, 1.065), (1.5,.038,.079), dark)
    for j in range(-8,9):
        block('Gallery wall', (j*.095, 1.55, .362), (.093,.095,.725), clay)
    ring('Island', (0,.05,0), 0, .266, -.004,.101, stone, True)
    ring('Footing', (0,.05,0), 0, .16, .097,.03, dark, True)
    for i in range(9):
        hoop = ring('Orbital', (0,.05,.424), .272, .298, -.008,.016, metal,
                    n=160, bevel=.002)
        hoop.rotation_euler.z = i*pi/9


def lounge():
    """Supplement the imported chair and sofa with shadowing and fine detail."""
    brass, blue, dark, white = [bpy.data.materials[n] for n in
                               ('Anodised gold','Petrol enamel','Black oxide','Glazed ivory')]
    oak = finish('Walnut', (.188,.064,.021), rough=.36)
    weave = finish('Rug', (.45,.357,.228), rough=.84)
    block('Carpet', (0,-.173,.001), (.688,.159,.002), weave)
    for j in range(43):
        block('Fringe', (j*.0156-.327,-.258,.001), (.003,.011,.002), weave, .0004)
    for z in (.045,.155,.265,.375):
        block('Floating shelf', (-.184,.408,z), (.57,.052,.006), oak)
    for j in range(37):
        h = .044 + (j*7 % 13)*.0027
        x = -.431 + .011*j
        z = .268 if j < 15 else .378
        block('Binding', (x,.404,z+h/2), (.010,.04,h), (blue, dark, oak, white)[j%4])
        block('Foil', (x,.383,z+.011), (.009,.001,.002), brass, .0002)
    p = (-.068,-.128,.002)
    ring('Top', p, 0, .096, .079, .008, oak, True, bevel=.001)
    ring('Post', p, 0, .023, 0,.079, dark, True)
    ring('Base', p, 0,.062, 0,.005, brass, True)
    spindle('Ceramic', (-.086,-.143,.089), [(0,0),(.023,0),(.027,.028),(.012,.058),
            (.012,.074),(.010,.074),(.010,.058),(.024,.027),(.02,.004),(0,.004)], white)
    for i in range(3):
        p = (-.306+i*.084,.126,.282+.041*i)
        ring('Flex', p, 0,.0013,.064,.46, dark, True, n=18)
        spindle('Pendant', p, [(.045,0),(.046,0),(.017,.064),(.015,.064)], brass)
