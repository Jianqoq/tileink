"""Export a rigid slat array and a linear-light coverage proxy.

The source boxes still have real openings. For subpixel gaps a triangular
reconstruction kernel preserves each gap's integral on the top face. The
other sides use the mean coverage. No camera-dependent vertex snapping.
"""
from dataclasses import dataclass
from math import isfinite
from meshes import Shape, Scene


@dataclass(frozen=True)
class Deck:
    width: float
    height: float
    length: float
    pitch: float
    count: int

    def __post_init__(self):
        if (self.count < 3 or not 0 < self.pitch - self.length <= self.pitch / 4
                or not all(isfinite(v) and v > 0 for v in
                           (self.width, self.height, self.length, self.pitch))):
            raise ValueError("expected separated slats with narrow gaps")

    def emit(self, shape, paint, start, y):
        # A proxy needs a tight bound even if other meshes use the
        # same paint. Keep the previously emitted faces as their own draw.
        other = shape.parts.pop(paint, None)
        for i in range(self.count):
            shape.box(paint, 0, y, start + i*self.pitch,
                      self.width, self.height, self.length)
        shape.filtered = (self, paint, start, y, other)

    def proxy(self, paint, start, y):
        mesh = Shape()
        gap = self.pitch - self.length
        left = start - self.length/2
        right = start + (self.count-1)*self.pitch + self.length/2
        lo, hi = y-self.height/2, y+self.height/2
        x = self.width/2
        mesh.face(paint, (-x,lo,left),(x,lo,left),(x,lo,right),(-x,lo,right))
        mesh.face(paint, (-x,lo,left),(-x,lo,right),(-x,hi,right),(-x,hi,left))
        mesh.face(paint, (x,lo,right),(x,lo,left),(x,hi,left),(x,hi,right))
        average = 1 - (self.count-1)*gap/(right-left)
        colors = [(average,)*3]*12
        mesh.face(paint, (-x,lo,left),(-x,hi,left),(x,hi,left),(x,lo,left))
        mesh.face(paint, (x,lo,right),(x,hi,right),(-x,hi,right),(-x,lo,right))
        colors.extend([(1.,)*3]*8)
        radius = self.pitch/4
        knots = [(left, 1.)]
        for i in range(self.count-1):
            z = start + self.pitch*(i+.5)
            knots.extend([(z-radius, 1.), (z, 1-gap/radius), (z+radius, 1.)])
        knots.append((right, 1.))
        for (a, ca), (b, cb) in zip(knots, knots[1:]):
            mesh.face(paint, (-x,hi,a),(-x,hi,b),(x,hi,b),(x,hi,a))
            colors.extend([(c,)*3 for c in (ca, cb, cb, ca)])
        return mesh, colors


class FilteredScene(Scene):
    def mesh(self, shape):
        index = super().mesh(shape)
        if hasattr(shape, "filtered"):
            deck, paint, start, y, other = shape.filtered
            if other:
                positions, normals, indices = other
                attrs = dict(POSITION=self.buffer(positions), NORMAL=self.buffer(normals))
                self.data["meshes"][index]["primitives"].append(dict(
                    attributes=attrs, indices=self.buffer(indices, True),
                    material=self.palette.index(paint)))
            proxy, colors = deck.proxy(paint, start, y)
            target = super().mesh(proxy)
            row = self.data["meshes"][target]["primitives"][0]
            row["attributes"]["COLOR_0"] = self.buffer(colors)
            base = self.data["meshes"][index]["primitives"][list(shape.parts).index(paint)]
            base["extras"] = dict(tileinkLods=[
                dict(mesh=target, axis="Z", error=(deck.pitch-deck.length)/2)])
        return index
