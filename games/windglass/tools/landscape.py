"""Regenerate the authored mountain pass and articulated courier without a DCC dependency."""
from math import cos, sin, tau
from pathlib import Path
from random import Random
from meshes import Scene, Shape

scene = Scene(dict(
    ochre='ffaf24', saffron='ffca49', red='c53834', coral='f05c42', ink='192843',
    boot='34293a', hide='884533', gold='ffb853', lamp='ffdb78', mint='5fffe5',
    teal='167578', jade='22b29c', spruce='184858', pine='267373', moss='40a58a',
    snow='fff1ce', stone='a78b8c', slate='515168', cliff='777695',
    far='a497ae', milk='ffdfaf', iris='5961a5', canvas='eb8855'))
node = scene.node
rng = Random(747)


def courier():
    g = Shape()
    g.turn('ink',0,0,0,[(.44,.32),(.61,.34),(1.13,.28)],12,.75)
    g.turn('ochre',0,0,0,[(.56,.37),(1.1,.33),(1.24,.25)],12,.81)
    g.turn('saffron',0,0,0,[(1.14,.28),(1.26,.41),(1.57,.46),(1.79,.37),(1.9,.19),(1.93,.04)],12,.96)
    g.turn('ink',0,1.45,-.3,[(-.18,.2),(-.12,.32),(.12,.32),(.19,.17)],12,.56)
    for x in (-.115,.115):
        g.box('mint',x,1.46,-.478,.044,.093,.02)
        g.box('boot',x*1.53,.89,.25,.065,.69,.075)
        g.box('gold',x*1.53,.66,.294,.08,.05,.018)
        g.post('hide',x*3.6,1.41,.02,.067,.21)
    g.turn('coral',0,1.2,0,[(-.11,.39),(.02,.44),(.09,.39)],12)
    g.box('boot',0,.885,.327,.447,.411,.237)
    g.box('hide',0,.983,.413,.456,.17,.108)
    g.box('gold',0,1.026,.472,.145,.034,.03)
    g.jewel('gold',0,.845,.48,.123,.292,4)
    g.jewel('mint',0,.845,.523,.078,.195,4)
    g.post('red',0,1.89,0,.07,.117)
    g.jewel('lamp',0,2.022,0,.086,.191)
    hero=node('Courier',g,(0,0,21))
    scarf=Shape()
    # A continuous tapered ribbon with a stripe woven through both faces.
    edge=[]
    for k in range(10):
        x,y,z=-.059*k,-.045*k+.061*sin(k*.74),.077*k
        edge.append([(x+dx,y+.36*dx+dy,z+.32*dx) for dx,dy in
                     ((-.126,0),(-.126,.046),(.126,.046),(.126,0))])
    for j,(a,b) in enumerate(zip(edge,edge[1:])):
        for i in range(4):
            scarf.face('milk' if j==7 else 'coral',a[i],a[i-1],b[i-1],b[i])
    scarf.face('coral',*edge[-1][::-1])
    node('Silk',scarf,(-.28,1.176,.27),hero)
    leg=Shape()
    leg.post('ink',0,-.404,0,.124,.48)
    leg.post('hide',0,-.39,0,.146,.083)
    leg.box('boot',0,-.49,-.036,.243,.202,.341)
    leg.box('gold',0,-.433,.139,.156,.04,.02)
    boot=scene.mesh(leg)
    node('Leg L',boot,(-.165,.59,0),hero)
    node('Leg R',boot,(.165,.59,0),hero)
    sleeve=Shape()
    sleeve.post('ochre',0,-.32,0,.134,.386)
    sleeve.post('coral',0,-.3,0,.142,.065)
    arm=node('Lantern arm',sleeve,(.367,1.071,0),hero)
    lower=Shape()
    lower.post('ink',0,-.28,0,.105,.29)
    lower.post('gold',0,-.22,0,.11,.045)
    elbow=node('Elbow',lower,(0,-.32,0),arm)
    hand=Shape()
    hand.post('ink',0,-.085,0,.121,.157)
    hand.jewel('lamp',0,-.25,0,.132,.27)
    hand.post('gold',0,-.402,0,.107,.052)
    node('Wick',hand,(0,-.28,0),elbow)
    sleeve.post('ink',0,-.61,0,.114,.31)
    sleeve.post('gold',0,-.503,0,.12,.051)
    node('Arm L',sleeve,(-.367,1.071,0),hero)


def keepers():
    npc=Shape()
    npc.turn('teal',0,0,0,[(0,.43),(.15,.44),(1.32,.274)],10)
    npc.post('gold',0,.161,0,.444,.066,10)
    npc.post('ink',0,1.21,0,.326,.487)
    npc.post('red',0,1.24,0,.394,.146)
    npc.turn('ochre',0,1.677,0,[(0,.632),(.082,.648),(.386,.053)],12)
    for x in (-.122,.122):
        npc.box('lamp',x,1.49,.31,.063,.104,.04)
    npc.post('hide',.47,0,0,.034,1.96)
    npc.jewel('mint',.47,2.132,0,.157,.41)
    node('Mira',npc,(-1.85,0,19.23),yaw=.58)
    guide=Shape()
    guide.jewel('teal',0,0,0,.313,.671)
    guide.jewel('mint',0,0,.167,.127,.35)
    for side in [-1,1]:
        guide.jewel('lamp',side*.296,.074,0,.118,.529)
        guide.box('gold',side*.331,.194,0,.119,.243,.05)
    node('Wisp',guide,(1.62,1.13,19.53))


def towers():
    g=Shape()
    g.post('slate',0,-.55,0,1.54,.659,12)
    g.post('milk',0,.056,0,1.21,.151,12)
    g.post('teal',0,.16,0,.91,.64)
    g.post('gold',0,.787,0,.955,.115)
    g.jewel('mint',0,1.932,0,.554,1.76)
    for x in (-1.82,1.82):
        g.turn('slate',x,0,0,[(-.614,.483),(5.62,.334),(6.14,.127)],6)
        for y in (.41,3.91,5.32):
            g.post('gold',x,y,0,.441,.179,6)
        g.box('coral',x*1.21,3.44,0,.613,2.887,.12)
    g.box('gold',0,4.93,0,5.27,.265,.516)
    g.box('teal',0,5.216,0,5.624,.314,.716)
    g.jewel('lamp',0,5.65,0,.394,1.363)
    beacon=scene.mesh(g)
    for i,xyz in enumerate([(0,0,-22),(-26,0,3),(26,0,3)]):
        node(f'Bell {i+1}',beacon,xyz,yaw=[0,.731,-.731][i])
    tent=Shape()
    # The stripe is painted on the fabric. A second capped shell left a thin
    # sunlit ledge that broke into bright points as the camera moved.
    fabric = [(h, 2.89 + (.295 - 2.89) * (h + .26) / 4.14)
              for h in (-.26, 1.66, 2.06, 3.88)]
    tent.turn(('canvas','milk','canvas'),0,0,0,fabric,8)
    tent.post('boot',0,3.73,0,.092,1.633)
    tent.box('red',.82,5.06,0,1.641,.67,.066)
    tent.box('hide',0,.824,2.21,1.326,1.795,.624)
    tent.box('ink',0,.791,2.52,1.071,1.617,.037)
    node('Wayhouse',tent,(-6.72,0,15.33),yaw=.733)

def horizon():
    peaks=Shape()
    for i in range(43):
        a=i*tau/43
        r=rng.uniform(62,74)
        x,z=sin(a)*r,cos(a)*r
        h=rng.uniform(12,23)
        w=rng.uniform(12,19)
        peaks.turn('far' if i%3 else 'cliff',x,0,z,[(-6,w),(h*.661,w*.377)],7)
        peaks.turn('snow',x,0,z,[(h*.661,w*.377),(h,.11)],7)
    node('Opal range',peaks,(0,0,0))
    tree=Shape()
    tree.post('hide',0,-.523,0,.211,3.396)
    for j,color in enumerate(('spruce','pine','moss')):
        w=1.243-.23*j
        tree.turn(color,0,1+j*1.119,0,[(0,w),(.28,w*1.03),(2.79,.07)],8)
    fir=scene.mesh(tree)
    for i,(x,z) in enumerate([(4,15),(6,16),(-4,9),(9,8),(-12,-2),(15,-10),
                              (22,24),(-17,22),(8,31),(-13,31),(18,-17),(-19,-21),
                              (-8,-24),(5,-20),(4,-25),(11,11),(-24,14),(25,-12)]):
        node(f'Fir {i+1}',fir,(x,0,z))
    flowers=Shape()
    for _ in range(470):
        x,z=rng.uniform(-30,30),rng.uniform(-31,29)
        if abs(x)<1.6 or x*x+z*z>31**2:
            continue
        h=rng.uniform(.14,.31)
        flowers.post('pine',x,-.11,z,.032,h+.099,4)
        flowers.jewel(rng.choice(('lamp','snow','coral')),x,h,z,.12,.193,5)
    node('Fireweed',flowers,(0,0,0))
    arch=Shape()
    for side in (-1,1):
        x=side*2.61
        arch.post('slate',x,-.21,0,.619,1.02)
        arch.post('hide',x,.7,0,.284,4.97)
        arch.post('gold',x,1.35,0,.319,.193)
        arch.box('coral',side*3.329,3.367,0,1.019,2.73,.08)
        arch.box('gold',side*3.329,2.32,0,1.04,.109,.09)
        arch.jewel('lamp',side*1.839,3.586,0,.293,.793)
        arch.post('hide',side*1.839,3.907,0,.031,.814)
    arch.box('hide',0,4.73,0,8.553,.29,.57)
    arch.box('teal',0,5.174,0,8.319,.41,.77)
    arch.box('gold',0,5.411,0,8.5,.083,.811)
    arch.jewel('gold',0,4.947,.45,.561,1.408,4)
    arch.jewel('mint',0,4.947,.7,.329,.903,4)
    node('Sun gate',arch,(0,0,8))
    for side in [-1,1]:
        node('Gate post',None,(side*2.61,0,8))


if __name__ == '__main__':
    courier()
    keepers()
    towers()
    horizon()
    scene.write(Path(__file__).resolve().parents[1]/'assets'/'Valley.glb')
