"""Author the Headland ferry terminal in the existing trail coordinate frame."""
import math
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT.parent / "breakwater" / "tools"))
from optics import Scene, Shape, dielectric


def pendant():
    # The local origin is the light below the diffuser. A closed opaque
    # shade around the origin would shadow the emitter in every direction.
    form = Shape()
    form.turn("Opal", 0, 0, 0, [(0.04, .07), (.08, .137), (.245, .137)], 20)
    form.turn("Copper", 0, 0, 0, [(.24, .23), (.27, .23), (.35, .12), (.40, .09)], 24)
    form.post("Iron", 0, .395, 0, .035, .49)
    for j in range(6):
        a = j * math.tau / 6
        form.post("Copper", .142 * math.sin(a), .066, .142 * math.cos(a), .007, .19)
    return form


def terminal():
    scene = Scene(dict(Glass="ffffff", Iron="24434b", Copper="d48948", Oak="86553b",
                       Pine="a37954", Teak="714630", Trim="ffe5ae", Opal="ffe3a1",
                       Wick="e37d32", Slate="324652", Enamel="1f7277"))
    dielectric(scene, 0, 1.5, .065, [.70, .87, .91])
    for m in scene.data["materials"]:
        pbr = m["pbrMetallicRoughness"]
        if m["name"] == "Opal":
            m["emissiveFactor"] = [1., .62, .25]
        if m["name"] in ("Copper", "Iron", "Enamel"):
            pbr.update(metallicFactor=.8, roughnessFactor=.29)
        if m["name"] in ("Oak", "Teak", "Pine"):
            pbr.update(roughnessFactor=.46)
    roof = Shape()
    roof.box("Iron", 0, 3.95, 0, 6.3, .16, 16.35)
    roof.box("Pine", 0, 3.84, 0, 5.7, .07, 16.05)
    for j in range(-4, 5):
        roof.box("Teak", j*.65, 3.8, 0, .035, .055, 16.05)
    for z in range(-8, 9, 2):
        roof.box("Oak", 0, 3.71, z, 5.7, .18, .145)
        roof.box("Copper", 0, 3.62, z, 5.72, .028, .15)
    scene.node("Canopy", roof, [0, 3, -6])
    deck = Shape()
    deck.box("Teak", 0, -.054, 0, 5.68, .1, 16.1)
    for j in range(24):
        x = (j-11.5)*.23
        for k in range(4):
            z = (k-1.5)*4
            deck.box(("Pine", "Oak", "Teak", "Oak", "Pine")[(j*7+k)%5], x, .004, z, .227, .02, 3.99)
            for side in [-1, 1]:
                deck.post("Iron", x, .014, z+side*1.94, .009, .003)
    for x in [-1.24, 1.24]:
        deck.box("Trim", x, .016, 0, .033, .003, 16)
    scene.node("Boardwalk", deck, [0, 3, -6])
    lamp = scene.mesh(pendant())
    for sign in [-1, 1]:
        side = Shape()
        for z in range(-8, 9, 2):
            side.box("Iron", 0, 1.86, z, .18, 3.72, .14)
            for y in [.18, 3.45]:
                side.box("Copper", 0, y, z, .208, .085, .17)
            for y in [1.03, 2.93]:
                side.box("Oak", 0, y, z, .20, .09, .17)
        for j in range(8):
            z = j*2-7
            side.box("Enamel", 0, .47, z, .116, .94, 1.86)
            for k in range(-4, 5):
                side.box("Iron", 0, .47, z+k*.20, .129, .92, .022)
            side.box("Glass", 0, 2.31, z, .025, 2.54, 1.86)
            side.box("Iron", 0, 2.27, z, .064, 2.56, .046)
            side.box("Iron", 0, 2.94, z, .069, .055, 1.86)
        for y in [.07, .93, 3.6]:
            side.box("Copper", 0, y, 0, .24, .08, 16.16)
        side.box("Oak", 0, 1., 0, .32, .075, 16.18)
        scene.node("Sea wall", side, [sign*2.68, 3, -6])
        for j in range(6):
            scene.node("Swing lamp", lamp, [sign*1.94, 5.96, 1-j*2.8])
        for j in range(3):
            z = -2-j*4.6 + .5*sign
            cargo = Shape()
            cargo.box("Teak", 0, .42, 0, .84, .78, 1.38)
            for k in range(7):
                cargo.box("Pine" if k%3 else "Oak", 0, .83, (k-3)*.197, .86, .07, .193)
            for k in [-.55, .55]:
                cargo.box("Iron", 0, .45, k, .89, .88, .075)
                cargo.box("Copper", 0, .63, k, .91, .11, .09)
            cargo.box("Trim", 0, .46, 0, .86, .20, .47)
            for k in [-.1, 0, .1]:
                cargo.box("Wick", 0, .46, k, .87, .126, .044)
            scene.node("Freight", cargo, [sign*1.98, 3, z])
    return scene


if __name__ == "__main__":
    terminal().write(ROOT / "assets" / "Terminal.glb")
