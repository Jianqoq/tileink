"""Build Breakwater's reusable mesh library. Run from any directory with Python 3."""
from pathlib import Path
from math import cos, sin, tau
from random import Random
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT.parent / "windglass" / "tools"))
from meshes import Scene, Shape

COLORS = dict(basalt="495365", rock="80879a", sand="e8bd83", meadow="83b466",
              bark="683e37", pine="146353", leaf="309370", cream="fff2ce",
              gold="ffbd37", roof="ce4c31", blue="267888", ink="163654",
              lamp="ffe289", plank="bb7146", orange="ff6c30", rope="dab878")


def village(seed):
    """One reusable landing per biome, including distant landmarks."""
    rng = Random(seed)
    s = Shape()
    s.turn(["basalt", "rock", "sand", "meadow"], 0, 0, 0,
           [(-6, 38), (0.35, 35), (1.3, 33), (1.7, 31), (2.25, 30)], 20)
    for j in range(25):
        a = rng.random() * tau
        r = rng.uniform(29, 34)
        x, z = r * sin(a), r * cos(a)
        if abs(x) > 5:
            s.turn("rock", x, -1, z, [(0, 3), (rng.uniform(2, 4), 1.5)], 5)
    # Fisher cottages with gables, chimneys, window lights and awnings.
    for j in range(7):
        x, z = (-15 + (j % 4) * 10, 14 - (j // 4) * 12)
        h = rng.uniform(4, 8)
        roof = ("roof", "blue", "roof", "ink")[(seed+j) % 4]
        s.box("cream", x, 2+h/2, z, 7, h, 7)
        y = 2 + h
        s.box("plank", x, 2.4, z, 7.2, .42, 7.2)
        for side in [-1, 1]:
            e = x + side * 4.1
            s.face("cream", (x, y+3, z+side*3.5), (x-side*3.5, y, z+side*3.5),
                   (x+side*3.5, y, z+side*3.5))
            s.face(roof, (x, y+3.25, z+side*4), (e, y-.35, z+side*4),
                   (e, y-.35, z-side*4), (x, y+3.25, z-side*4))
            s.box("ink", x+side*2, 4.4, z+3.55, 1.6, 1.85, .15)
            s.box("lamp", x+side*2, 4.4, z+3.65, 1.2, 1.4, .09)
        s.box(roof, x, 3.65, z+3.55, 1.35, 2.8, .2)
        s.box("basalt", x-2, y+1.5, z-1, .9, 3.6, .95)
    for j in range(65):
        a = rng.uniform(-1.42, 1.42)
        r = rng.uniform(10, 29)
        x, z = r*sin(a), -r*cos(a)
        if abs(x) < 7 and z < -16:
            continue
        h = rng.uniform(4, 13)
        s.post("bark", x, 2, z, .38, h*.45, 5)
        for i, color in enumerate(["pine", "leaf"]):
            s.turn(color, x, 2+h*(.19+.29*i), z, [(0, h*(.24-.055*i)), (h*.61, .03)], 6)
    s.turn(["basalt", "cream", "roof", "cream", "roof", "ink", "lamp", "ink"], 0, 2, -21,
           [(0,5),(2,4),(9,3.5),(14,3.1),(19,2.8),(24,2.4),(25,3.3),(28,2.3),(31,.1)], 12)
    s.post("gold", 0, 32, -21, .21, 5)
    s.box("orange", 2.1, 35, -21, 4, 1.7, .12)
    # Pier ends at the island collision boundary.
    for j in range(10):
        s.box("plank", 0, 1.94, 29+j*.82, 4, .35, .78)
        if j % 3 == 0:
            for x in (-1.8, 1.8):
                s.post("bark", x, -1, 29+j*.82, .22, 3.6)
    return s


def launch(scenery):
    hull = Shape()
    hull.turn(["ink", "orange", "cream", "plank"], 0, 0, 0,
              [(-.66,.65),(.22,1.22),(.45,1.26),(.61,1.29),(.64,1.19)], 10, 2.36)
    hull.box("cream", 0, .86, -.96, 1.9, .42, .56)
    hull.box("blue", 0, 1.23, -.96, 1.85, .35, .12)
    for x in [-.86,.86]:
        hull.box("ink", x,.57,1.38,.25,.44,.45)
    ship = scenery.node("Launch", hull, [0, .08, 60])
    keeper = Shape()
    for x in [-.19, .19]:
        keeper.post("ink", x, 0, 0, .16, .58)
    keeper.turn(["gold","orange","gold"], 0, .31, 0,
                [(0,.46),(.62,.38),(.78,.46),(.87,.31)], 10)
    keeper.post("bark", 0, 1.08, 0, .32, .48)
    keeper.turn("gold", 0, 1.42, 0, [(0,.54),(.09,.54),(.13,.37),(.4,.24)])
    keeper.box("orange", 0, .82, .4, .57, .6, .22)
    keeper.box("cream", 0, .84, .52, .58, .11, .04)
    body = scenery.node("Keeper", keeper, [0, .65, .12], ship)
    sleeve = Shape()
    sleeve.post("gold", 0, -.51, 0, .15, .6)
    sleeve.post("ink", 0, -.66, 0, .14, .19)
    for x in [-.49, .49]:
        scenery.node("Sleeve", sleeve, [x, .97, 0], body)
    ferry = Shape()
    ferry.turn(["ink","cream","blue"], 0,0,0,[(-.8,1),(.43,2),(.85,2.2),(.91,2.15)], 10, 2.45)
    ferry.box("cream",0,1.85,0,2.85,2,4.8)
    ferry.box("ink",0,2.25,0,2.93,.57,4.9)
    ferry.box("roof",0,2.91,0,3.4,.2,5.2)
    ferry.post("gold",0,3,1,.46,1.45)
    mesh = scenery.mesh(ferry)
    for z in range(-600, 601, 240):
        scenery.node("Ferry", mesh, [26, 0, z], yaw=tau/4)


def generate():
    scene = Scene(COLORS)
    launch(scene)
    towns = [scene.mesh(village(i)) for i in range(4)]
    rng = Random(172)
    for x in range(-3, 4):
        for z in range(-3, 4):
            if x == z == 0:
                scene.node("Home port", towns[0], [0,0,0])
            else:
                at = [x*240 + rng.randint(-28,28), 0, z*240 + rng.randint(-28,28)]
                scene.node("Island", rng.choice(towns), at, yaw=rng.random()*tau)
    scene.write(ROOT / "assets/Harbor.glb")


if __name__ == "__main__":
    generate()
