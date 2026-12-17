"""Small mechanical and optical features for the paired Cycles exports.
All dimensions in metres. Export evaluated solids, not preview-only curves.
"""
from math import cos, sin, tau
import bpy
import workshop as w


def metal(name):
    return bpy.data.materials[name]


def taps(pos, radius, count, front, scale, material):
    # Rings are modelled on the lathe axis, then rotated onto world -Y.
    for i in range(count):
        a = tau * i / count
        x, y, z = pos
        w.ring('Socket head', (x+radius*cos(a), y, z+radius*sin(a)),
               .33*scale, scale, front, .63*scale, material, n=6, bevel=.00012)


def automotive():
    steel, gold, black = map(metal, ('316 satin', 'Anodised gold', 'Black oxide'))
    brake = w.finish('Brake ceramic', (.53, .048, .007), .32, .27)
    for side in (-1, 1):
        for x in (-.209, .201):
            p = (x, side*.13, .083)
            taps(p, .0072, 5, -side*.0229, .00165, steel)
            w.ring('Polished rim shoulder', p, .041, .0423, -side*.0219, .00055,
                   gold, bevel=.00015)
            w.block('Opposed piston caliper', (x-.026, side*.15, .083),
                    (.012, .008, .026), brake, .003)
            for i in range(32):
                a = tau*i/32
                q = (x+.0568*cos(a), side*.13, .083+.0568*sin(a))
                w.block('Tread block', q, (.001, .032, .006), black, .00025).rotation_euler.y = -a
    for i in range(7):
        w.block('Radiator slat', (.3204, 0, .080+i*.0033),
                (.0015, .144, .00065), steel, .00012)


def machine():
    steel, black, gold = map(metal, ('316 satin', 'Black oxide', 'Anodised gold'))
    for x, r in ((-.102, .131), (.108, .079)):
        p = (x, 0, .174)
        for i in range(3):
            w.ring('Turned groove', p, r*(.80+.052*i), r*(.81+.052*i),
                   .0372, .0004, black, n=96, bevel=.00008)
        w.ring('Bearing cover', p, .012, .023, .0615, .004, steel)
        taps(p, .018, 10, .0657, .0029, gold)
        for i in range(16):
            a = tau*i/16
            w.ring('Dowel', (x+r*.695*cos(a), 0, .174+r*.695*sin(a)),
                   0, .003, .02925, .002, steel, n=16)
    for k in range(23):
        v = .012 if k % 5 == 1 else .006
        w.block('Scale graduation', (-.22+.02*k,.0438,.040+v/2),
                (.0012,.0004,v), gold,.00006)


def interior():
    wool, blue, brass = map(metal, ('Parchment', 'Petrol enamel', 'Anodised gold'))
    w.block('Flatwoven rug', (0, -.062, .002), (.64,.445,.004), blue, .0018)
    for s in (-1, 1):
        for i in range(4):
            w.block('Rug border', (s*(.30-i*.004),-.062,.0042),
                    (.0014,.439,.00035), wool, .0001)
        for k in range(46):
            w.block('Knotted fringe', (.0132*k-.297, -.062+s*.226, .001),
                    (.0022,.012,.0014), wool, .00045)
    for x in (-.18,.19):
        for j in range(4):
            for k in range(3):
                w.ring('Tuft', (x-.048+.032*j,.136+.006*k,.136+.035*k),
                       0,.0036,.005,.002,brass,n=24)
    for x in (-.064,.062):
        w.ring('Saucer', (x,-.104,.0901), 0,.022,0,.0015,wool,True)
        w.spindle('Espresso cup', (x,-.104,.0917), [(0,0),(.010,0),(.016,.025),
                  (.014,.025),(.009,.003),(0,.003)], wool,segments=64)
        w.ring('Gilt lip', (x,-.104,.0917),.0154,.0162,.024,.0011,brass,True)


def glass():
    # A separate closed liquid with a narrow meniscus gap avoids coincident
    # faces. It uses its own index, not the flint index of the container.
    water = w.finish('Water', (.992,.999,1.), rough=.0,glass=True)
    water.node_tree.nodes['Principled BSDF'].inputs['IOR'].default_value = 1.333
    w.materials[water.name]['ior'] = 1.333
    for i,x in enumerate((-.194,0,.194)):
        h = (.201,.285,.177)[i]
        # Remove the original internal calibration bead before filling.
        for ob in tuple(bpy.context.scene.objects):
            if ob.name.startswith('Precision sphere') and abs(ob.location.x-x)<1e-5 and abs(ob.location.z-.103)<1e-5:
                bpy.data.objects.remove(ob,do_unlink=True)
        w.spindle('Meniscus', (x,0,.0341), [(0,.0195),(.059,.023),(.061,.046),
                  (.060,h*.58),(.059,h*.58),(.057,h*.58-.0018),(0,h*.58-.002)],
                  water, segments=96,bevel=0)
        for j in range(11):
            width = .022 if j%5==0 else .010
            w.block('Volumetric graduation', (x,-.070,.094+j*.005),
                    (width,.00045,.0008),metal('Anodised gold'),.0001)


def add(scene):
    {'machine':machine, 'interior':interior, 'automotive':automotive, 'glass':glass}[scene]()
