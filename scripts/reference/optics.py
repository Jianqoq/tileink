"""A tabletop rangefinder, detached objective and machined shutter assembly."""
from math import pi, sin, cos, tau
import bpy
from workshop import block, ring, spindle, finish


def build():
    metal = bpy.data.materials['316 satin']
    brass = bpy.data.materials['Anodised gold']
    enamel = bpy.data.materials['Petrol enamel']
    black = bpy.data.materials['Black oxide']
    ivory = bpy.data.materials['Glazed ivory']
    scarlet = bpy.data.materials['Cinnabar']
    glass = bpy.data.materials['Optical glass']
    hide = finish('Graphite grip', (.022,.029,.034), rough=.68)
    coating = finish('Coated optic', (.013,.04,.064), .75, .135)
    body = (.061,.044,.139)
    block('Chassis',body,(.382,.136,.22),metal,.021)
    block('Grip sleeve',body,(.385,.141,.158),hide,.016)
    block('Top plate',(.061,.044,.234),(.388,.144,.047),metal,.011)
    block('Base shoe',(.061,.044,.037),(.382,.138,.022),black,.006)
    block('Raised grip',(.215,-.04,.13),(.068,.073,.16),hide,.024)
    for k in range(15):
        block('Grip rib',(.22,-.077,.067+k*.009),(.036,.003,.003),black,.001)
    for x,w in [(-.076,.05),(.123,.034)]:
        block('Rangefinder bezel',(x,-.03,.234),(w,.009,.033),black,.004)
        block('Rangefinder front',(x,-.036,.234),(w-.008,.004,.025),coating,.003)
        block('Viewfinder pane',(x,-.0395,.234),(w-.01,.002,.023),glass,.0006)
    for x,r in [(-.081,.032),(.143,.03),(.218,.019)]:
        ring('Control bush',(x,.04,.2575),0,r+.004,0,.005,black,True,64)
        ring('Speed dial',(x,.04,.2625),0,r,0,.019,metal,True,64)
        ring('Dial face',(x,.04,.2815),0,r*.85,0,.001,black,True,64)
        for k in range(48):
            a=tau*k/48
            block('Knurl',(x+r*cos(a),.04+r*sin(a),.272),(.002,.002,.012),metal,.0004).rotation_euler.z=a
            if k%4==0:
                block('Index',(x+.68*r*cos(a),.04+.68*r*sin(a),.2826),(.005,.001,.0002),
                      scarlet if k==0 else ivory,0).rotation_euler.z=a
    ring('Release',(.218,.04,.2825),0,.01,0,.005,scarlet,True,48)
    for s in (-1,1):
        block('Hot shoe rail',(.028+s*.022,.065,.263),(.009,.063,.011),black,.002)
    centre=(.035,-.025,.131)
    for name,inside,r,z,h,m in [
            ('Bayonet',.063,.088,0,.012,metal),('Tubus',.054,.072,.012,.131,black),
            ('Lock ring',.072,.076,.016,.006,brass),('Aperture',.072,.075,.026,.02,metal),
            ('Focus',.072,.074,.056,.052,hide),('Witness ring',.072,.075,.113,.002,scarlet),
            ('Lens lip',.055,.073,.143,.005,metal),('Front seal',.054,.069,.148,.002,black)]:
        ring(name,centre,inside,r,z,h,m)
    for k in range(88):
        a=tau*k/88
        block('Focus tooth',(.035+.074*cos(a),-.107,.131+.074*sin(a)),(.002,.048,.0027),
              black,.0004).rotation_euler.y=-a
        if k%2==0:
            block('Distance mark',(.035+.075*cos(a),-.061,.131+.075*sin(a)),(.0008,.008 if k%8 else .015,.001),
                  scarlet if k==22 else black,.00015).rotation_euler.y=-a
    for k in range(9):
        a=tau*k/9
        block('Diaphragm',(.035+.029*cos(a),-.134-.00045*k,.131+.029*sin(a)),
              (.029,.0004,.051),black,.0001).rotation_euler.y=-a-.22
    ring('Backing',centre,0,.054,.096,.003,coating)
    spindle('Crown glass',centre,[(0,.121),(.051,.121),(.053,.124),(.053,.13)]+
            [(.052*i/16,.147-.016*(i/16)**2) for i in range(16,-1,-1)],glass,vertical=False,bevel=0)
    block('Indicator',(.139,-.028,.179),(.026,.006,.012),scarlet,.002)
    for x,z in [(-.104,.062),(-.104,.203),(.144,.061),(.144,.204)]:
        ring('Captive screw',(x,-.0266,z),0,.004,0,.0017,metal,n=16)
        block('Slot',(x,-.0284,z),(.006,.00035,.001),black,0).rotation_euler.y=.6
    # Standalone cutaway cell with a nested objective and clamp.
    pos=(-.226,-.042,.026)
    for i in range(6):
        ring('Cell',pos,.051,.069,i*.02,.02,enamel if i%2 else black,True)
        ring('Trim',pos,.069,.07,.018+i*.02,.002,brass if i==4 else metal,True)
    # Keep the closed glass clear of the backing and retaining sleeve.
    # Coplanar glass/metal hits can disagree about which medium the ray left.
    spindle('Objective',pos,[(0,.083),(.049,.083),(.050,.105),(.050,.113),(.043,.12),
                             (.032,.125),(.019,.128),(0,.129)],glass,vertical=True,bevel=0)
    ring('Rear optic',pos,0,.051,.074,.008,coating,True)
