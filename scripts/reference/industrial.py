"""Deterministic optical test assemblies. Coordinates in metres, no external assets."""
from math import cos, sin, tau, pi
import bpy
from workshop import block, ball, finish, ring, spindle, part


def material(name):
    return bpy.data.materials[name]


def interior():
    oak = finish('Smoked oak', (.21, .097, .042), rough=.45)
    wool = finish('Parchment', (.68, .56, .4), rough=.81)
    blue, brass, dark = map(material, ['Petrol enamel', 'Anodised gold', 'Black oxide'])
    for z in (.082, .184, .286, .388):
        block('Shelf', (-.17, .376, z), (.56, .107, .008), oak)
        block('Edging', (-.17, .321, z), (.56, .002, .0015), brass, .0002)
    for x in (-.45, -.19, .11):
        block('Stanchion', (x, .41, .21), (.009, .009, .42), brass)
    for k in range(24):
        i = k % 8
        h = .041 + ((7*k) % 11)*.0033
        x = -.314 + .012*i + (.225 if k//8 == 1 else 0)
        z = .086 + .102*(k//8)
        block('Book', (x, .369, z+h/2), (.011, .063, h), (blue, wool, dark, oak)[k%4])
        block('Spine foil', (x, .337, z+h*.72), (.008, .001, .002), brass, .0002)
    for x in (-.18, .19):
        block('Chair seat', (x, .088, .096), (.16, .151, .045), wool, .019)
        block('Chair back', (x, .157, .17), (.174, .04, .165), blue, .018).rotation_euler.x = -.15
        for s in (-1, 1):
            for y in (.038, .136):
                ring('Leg', (x+s*.079, y, 0), 0, .005, 0, .147, brass, True, 24)
            block('Armrest', (x+s*.079, .083, .152), (.019, .146, .013), oak, .004)
    ring('Table top', (0, -.061, 0), 0, .100, .081, .009, oak, True, bevel=.002)
    ring('Pedestal', (0, -.061, 0), 0, .023, 0, .081, brass, True)
    spindle('Vase', (0, -.061, .091), [(0,0),(.021,0),(.023,.042),(.014,.056),
            (.014,.077),(.012,.077),(.012,.054),(.019,.041),(.017,.006),(0,.006)], blue)
    for x in (-.11, .055):
        ring('Drop', (x, .192, 0), 0, .0016, .32, .24, dark, True, 20)
        spindle('Shade',(x,.192,.319),[(.053,0),(.055,0),(.016,.07),(.014,.07)],brass)
        ball((x,.192,.331),.021,wool)


def machine():
    steel, oxide, brass, red = map(material, ['316 satin','Black oxide','Anodised gold','Cinnabar'])
    for x, radius, teeth, z, metal in [(-.102, .131, 42, .174, steel), (.108, .079, 25, .174, brass)]:
        p = (x, .018, z)
        ring('Rim', p, radius*.75, radius-.006, 0, .037, metal)
        ring('Web', p, .021, radius*.77, .008, .021, oxide)
        ring('Bore', p, .012, .037, -.026, .084, metal, bevel=.001)
        ring('Lip', p, .013, .029, .058, .003, oxide)
        ring('Spline', p, 0, .0119, .034, .042, steel, n=16)
        for i in range(teeth):
            a = tau*i/teeth+(pi/teeth if x < 0 else 0.)
            block('Tooth',(x+radius*cos(a),-.0005,z+radius*sin(a)),
                  (.016,.036,.009),metal,.0012).rotation_euler.y=-a
        for i in range(8):
            a = tau*i/8
            point = (x+radius*.59*cos(a),.018,z+radius*.59*sin(a))
            ring('Recess',point,.0045,.008,.029,.0025,steel,n=32)
            ring('Hex',point,0,.005,.029,.006,metal,n=6)
        block('Support',(x,.085,.13),(.088,.046,.207),red,.009)
        ring('Rear mount',p,.023,.049,-.065,.025,oxide)
    for y in (.062, .105):
        block('Rail',(0,y,.045),(.55,.035,.036),oxide,.004)


def glass():
    flint, brass, black = map(material, ['Optical glass','Anodised gold','Black oxide'])
    for i, x in enumerate((-.194,0,.194)):
        h = (.201,.285,.177)[i]
        ring('Seat',(x,0,.026),0,.082,0,.008,black,True)
        ring('Rim',(x,0,.026),.078,.083,.003,.002,brass,True)
        spindle('Double wall',(x,0,.0341),[(0,0),(.058,0),(.071,.014),(.069,.045),
                (.068,h*.68),(.052,h*.77),(.026,h*.81),(.026,h),(.022,h),
                (.022,h*.79),(.049,h*.747),(.063,h*.67),(.064,.045),(.061,.022),(0,.019)],
                flint, segments=(16,96,32)[i],bevel=.00075)
        ring('Seal',(x,0,.0341),.0263,.029,h-.023,.021,brass,True)
        ball((x,0,h+.055),.03,flint)
        ball((x,0,.103),.041,flint)
        for j in range(7):
            block('Calibration bar',(x-.069+.023*j,.14,.13),(.006,.002,.204),
                  black if j%2 else brass,.0003)


def build(name):
    if name == 'optics':
        import optics
        optics.build()
        return
    {'machine':machine,'glass':glass,'automotive':automotive}[name]()


def coachwork(name, stations, mat):
    # Longitudinal stations define half-width, sill and crown height.
    # A rolled shoulder and a narrow plinth avoid razor-sharp highlights.
    section = [(-.86,0),(-.99,.1),(-1,.6),(-.965,.84),(-.81,.96),
               (-.35,1),(.35,1),(.81,.96),(.965,.84),(1,.6),(.99,.1),(.86,0)]
    vertices = [(x, y*w, low+r*(high-low)) for x,w,low,high in stations for y,r in section]
    n = len(section)
    faces = [tuple(range(n)), tuple(reversed(range(len(vertices)-n,len(vertices))))]
    for i in range(len(stations)-1):
        for j in range(n):
            a, b = i*n+j, i*n+(j+1)%n
            faces.append((a,a+n,b+n,b))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(vertices,[],faces)
    ob = bpy.data.objects.new(name,mesh)
    bpy.context.collection.objects.link(ob)
    bpy.context.view_layer.objects.active=ob
    part(name,mat,smooth=True)
    ob.modifiers.new('Panel curvature','SUBSURF').levels=2
    return ob


def automotive():
    tire = finish('Vulcanised rubber', (.016,.018,.021), rough=.73)
    paint = finish('Racing green', (.032,.213,.183), .64,.18)
    tint = finish('Solar control', (.014,.032,.048), .37,.082)
    steel, oxide, gold, red, white = map(material, ['316 satin','Black oxide','Anodised gold','Cinnabar','Glazed ivory'])
    coachwork('GT monocoque',[
        (-.321,.106,.084,.155),(-.303,.128,.059,.163),(-.221,.135,.054,.177),
        (-.137,.126,.054,.17),(.048,.124,.054,.159),(.198,.135,.054,.168),
        (.273,.124,.053,.141),(.31,.11,.063,.128),(.32,.093,.075,.111)],paint)
    coachwork('Wraparound smoked glazing',[
        (-.24,.091,.148,.15),(-.101,.106,.151,.222),(-.057,.104,.152,.225),
        (.013,.101,.15,.222),(.069,.104,.144,.207),(.153,.112,.14,.145)],tint)
    coachwork('Roof panel',[(-.138,.081,.208,.213),(-.086,.086,.215,.226),
                            (.009,.086,.214,.225),(.054,.083,.207,.213)],paint)
    block('Intake',(.31,0,.09),(.018,.151,.032),oxide,.008)
    block('Splitter',(.295,0,.061),(.048,.238,.007),tire,.002)
    block('Brake light',(-.314,0,.129),(.009,.212,.019),red,.003)
    for i in range(-10,11):
        block('Intake fin',(.32,.006*i,.09),(.001,.0014,.021),steel,.0002)
    for s in (-1,1):
        block('Headlight',(.294,s*.089,.122),(.036,.049,.009),white,.004).rotation_euler.y=.33
        block('Sill',(-.011,s*.123,.059),(.284,.012,.014),oxide,.003)
        block('Mirror stem',(.086,s*.116,.165),(.006,.047,.007),oxide)
        block('Mirror cap',(.086,s*.141,.171),(.02,.027,.015),paint,.006)
        block('Door pull',(-.06,s*.126,.132),(.032,.005,.005),steel)
        block('Pillar',(-.041,s*.102,.181),(.009,.006,.065),oxide).rotation_euler.y=.11
        for x in (-.209,.201):
            p=(x,s*.13,.083)
            ring('Tyre',p,.042,.057,-.021,.042,tire,bevel=.004)
            ring('Rim',p,.036,.042,-.0215,.043,steel,bevel=.001)
            ring('Rotor',p,.01,.032,-s*.018,.002,oxide,bevel=.0003)
            ring('Hub',p,0,.011,-.022,.044,gold,n=32)
            for j in range(12):
                a=tau*j/12
                block('Spoke',(x+.023*cos(a),s*.15,.083+.023*sin(a)),
                      (.032,.004,.0036),steel,.0006).rotation_euler.y=-a
