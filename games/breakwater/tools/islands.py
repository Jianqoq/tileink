"""Build Breakwater's reusable mesh library. Run from any directory with Python 3."""
from pathlib import Path
from math import cos, sin, tau
from random import Random
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT.parent / "windglass" / "tools"))
from meshes import Shape
from filtered import Deck, FilteredScene

COLORS = dict(basalt="495365", rock="80879a", sand="e8bd83", meadow="83b466",
              bark="683e37", pine="146353", leaf="309370", cream="fff2ce",
              gold="ffbd37", roof="ce4c31", blue="267888", ink="163654",
              lamp="ffe289", plank="bb7146", orange="ff6c30", rope="dab878")


def village(seed, distant=False):
    """Both levels consume the same random layout and keep the same bounds.

    Removing whole landmarks changed the skyline and the fitted shadow volume.
    Simplify surfaces rather than changing which buildings the island owns.
    """
    rng = Random(seed)
    s = Shape()
    s.turn(["basalt", "rock", "sand", "meadow"], 0, 0, 0,
           [(-6, 38), (0.35, 35), (1.3, 33), (1.7, 31), (2.25, 30)], 20)
    for j in range(25):
        a = rng.random() * tau
        r = rng.uniform(29, 34)
        x, z = r * sin(a), r * cos(a)
        if abs(x) > 5:
            height = rng.uniform(2, 4)
            if not distant:
                s.turn("rock", x, -1, z, [(0, 3), (height, 1.5)], 5)
    # Fisher cottages with gables, chimneys, window lights and awnings.
    for j in range(7):
        x, z = (-15 + (j % 4) * 10, 14 - (j // 4) * 12)
        h = rng.uniform(4, 8)
        roof = ("roof", "blue", "roof", "ink")[(seed+j) % 4]
        s.box("cream", x, 2+h/2, z, 7, h, 7)
        y = 2 + h
        if not distant:
            s.box("plank", x, 2.4, z, 7.2, .42, 7.2)
        for side in [-1, 1]:
            e = x + side * 4.1
            s.face("cream", (x, y+3, z+side*3.5), (x-side*3.5, y, z+side*3.5),
                   (x+side*3.5, y, z+side*3.5))
            s.face(roof, (x, y+3.25, z+side*4), (e, y-.35, z+side*4),
                   (e, y-.35, z-side*4), (x, y+3.25, z-side*4))
            if distant:
                pane(s, "ink", x+side*2, 4.4, z+3.625, 1.6, 1.85)
                pane(s, "lamp", x+side*2, 4.4, z+3.695, 1.2, 1.4)
            else:
                s.box("ink", x+side*2, 4.4, z+3.55, 1.6, 1.85, .15)
                s.box("lamp", x+side*2, 4.4, z+3.65, 1.2, 1.4, .09)
        if distant:
            pane(s, roof, x, 3.65, z+3.65, 1.35, 2.8)
        else:
            s.box(roof, x, 3.65, z+3.55, 1.35, 2.8, .2)
        s.box("basalt", x-2, y+1.5, z-1, .9, 3.6, .95)
    for j in range(65):
        a = rng.uniform(-1.42, 1.42)
        r = rng.uniform(10, 29)
        x, z = r*sin(a), -r*cos(a)
        if abs(x) < 7 and z < -16:
            continue
        h = rng.uniform(4, 13)
        # Reserve the pier-to-beacon trail for the keeper and follow camera.
        # Test the widest crown, not just the trunk, in both detail levels.
        if abs(x) < 2.5 + .24*h:
            continue
        if distant:
            # Keep each crown at its authored height with two low-poly cones.
            for i, color in enumerate(("pine", "leaf")):
                y = 2+h*(.19+.29*i)
                r = h*(.24-.055*i)
                ring = [(x+r, y, z), (x, y, z-r), (x-r, y, z), (x, y, z+r)]
                for a, b in zip(ring, ring[1:]+ring[:1]):
                    s.face(color, a, b, (x, y+h*.61, z))
            continue
        s.post("bark", x, 2, z, .38, h*.45, 5)
        for i, color in enumerate(["pine", "leaf"]):
            s.turn(color, x, 2+h*(.19+.29*i), z, [(0, h*(.24-.055*i)), (h*.61, .03)], 6)
    s.turn(["basalt", "cream", "roof", "cream", "roof", "ink", "lamp", "ink"], 0, 2, -21,
           [(0,5),(2,4),(9,3.5),(14,3.1),(19,2.8),(24,2.4),(25,3.3),(28,2.3),(31,.1)], 8 if distant else 12)
    s.post("gold", 0, 32, -21, .21, 5)
    s.box("orange", 2.1, 35, -21, 4, 1.7, .12)
    # Pier ends at the island collision boundary.
    if distant:
        s.box("plank", 0, 1.94, 29+4.5*.82, 4, .35, 9*.82+.78)
        for x in (-1.8, 1.8):
            s.post("bark", x, -1, 29+9*.82, .22, 3.6, 4)
        return s
    Deck(4, .35, .78, .82, 10).emit(s, "plank", 29, 1.94)
    for j in range(10):
        if j % 3 == 0:
            for x in (-1.8, 1.8):
                s.post("bark", x, -1, 29+j*.82, .22, 3.6)
    return s


def pane(shape, color, x, y, z, w, h):
    """Only the +Z facade is exposed at a distance."""
    shape.face(color, (x-w/2, y-h/2, z), (x+w/2, y-h/2, z),
               (x+w/2, y+h/2, z), (x-w/2, y+h/2, z))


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


def generate(layers=False):
    scene = FilteredScene(COLORS)
    launch(scene)
    towns = [scene.mesh(village(i)) for i in range(1 if layers else 4)]
    if layers:
        for i in range(4):
            for prefix, distant in (("Skyline", True), ("Village", False)):
                name = f"{prefix}{i}"
                layer = FilteredScene(COLORS)
                layer.node(name, village(i, distant), [0, 0, 0])
                layer.write(ROOT / f"assets/{name}.glb")
    rng = Random(172)
    for x in range(-3, 4):
        for z in range(-3, 4):
            if x == z == 0:
                scene.node("Home port", towns[0], [0,0,0])
            else:
                at = [x*240 + rng.randint(-28,28), 0, z*240 + rng.randint(-28,28)]
                kind = rng.randrange(4)
                scene.node(f"Island {kind}" if layers else "Island",
                           None if layers else towns[kind], at, yaw=rng.random()*tau)
    scene.write(ROOT / "assets" / ("Archipelago.glb" if layers else "Harbor.glb"))


if __name__ == "__main__":
    generate("--layers" in sys.argv)
