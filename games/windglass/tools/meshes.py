"""Tiny flat-shaded glTF writer for Windglass. Coordinates are Y up in metres."""
import json
from math import cos, sin, sqrt, tau
from struct import pack


class Shape:
    def __init__(self):
        self.parts = {}

    def face(self, color, a, b, c, *tail):
        u = [x-y for x,y in zip(b,a)]
        v = [x-y for x,y in zip(c,a)]
        normal = [u[i-2]*v[i-1] - u[i-1]*v[i-2] for i in range(3)]
        length = sqrt(sum(x*x for x in normal))
        if length < 1e-9:
            return
        pos, normals, indices = self.parts.setdefault(color, ([], [], []))
        start = len(pos)
        pos.extend((a,b,c,*tail))
        normals.extend([tuple(x/length for x in normal)] * (3+len(tail)))
        for i in range(start+2,len(pos)):
            indices.extend([start,i-1,i])

    def turn(self, color, x, y, z, profile, n=10, depth=1, angle=0):
        """Use one color or one per interval. Only the two ends get caps."""
        count = len(profile) - 1
        bands = [color] * count if isinstance(color, str) else color
        if count < 1 or len(bands) != count:
            raise ValueError("expected one color per profile interval")
        def ring(h, r):
            return [(x+r*sin(angle+i*tau/n),y+h,z+depth*r*cos(angle+i*tau/n)) for i in range(n)]
        rings = [ring(h,r) for h,r in profile]
        self.face(bands[0],*rings[0][::-1])
        for paint,bottom,top in zip(bands,rings,rings[1:]):
            for i in range(n):
                self.face(paint,bottom[i-1],bottom[i],top[i],top[i-1])
        self.face(bands[-1],*rings[-1])

    def post(self, color, x, y, z, radius, height, n=8):
        self.turn(color,x,y,z,[(0,radius),(height,radius)],n)

    def box(self, color, x, y, z, w, h, d):
        r=w/sqrt(2)
        self.turn(color,x,y,z,[(-h/2,r),(h/2,r)],4,d/w,tau/8)

    def jewel(self, color, x, y, z, radius, height, sides=6):
        self.turn(color,x,y,z,[(-height/2,0.01*radius),(0,radius),(height/2,0.01*radius)],sides)


class Scene:
    def __init__(self, palette):
        self.blob = bytearray()
        self.palette = list(palette)
        self.data = dict(asset=dict(version='2.0'),scene=0,scenes=[dict(nodes=[])],
                         nodes=[],meshes=[],materials=[],bufferViews=[],accessors=[])
        for name, rgb in palette.items():
            color=[(v/255)**2.2 for v in bytes.fromhex(rgb)]
            values=dict(baseColorFactor=color+[1],metallicFactor=0.5 if name=='gold' else 0,
                        roughnessFactor=0.43 if name=='gold' else 0.8)
            material=dict(name=name,pbrMetallicRoughness=values)
            if name in ('mint','lamp','snow'):
                material['emissiveFactor']=[v*(0.22 if name=='snow' else 1) for v in color]
            self.data['materials'].append(material)

    def buffer(self, vectors, is_index=False):
        if is_index:
            raw=pack('<%dI'%len(vectors), *vectors)
        else:
            raw=pack('<%df'%(3*len(vectors)), *(k for p in vectors for k in p))
        i=len(self.data['accessors'])
        self.data['bufferViews'].append(dict(buffer=0,byteOffset=len(self.blob),byteLength=len(raw)))
        self.blob.extend(raw)
        acc=dict(bufferView=i,componentType=5125 if is_index else 5126,
                 count=len(vectors),type='SCALAR' if is_index else 'VEC3')
        if not is_index:
            acc.update(min=list(map(min,zip(*vectors))),max=list(map(max,zip(*vectors))))
        self.data['accessors'].append(acc)
        return i

    def mesh(self, shape):
        parts=[]
        for name,(pos,normals,indices) in shape.parts.items():
            attrs=dict(POSITION=self.buffer(pos),NORMAL=self.buffer(normals))
            parts.append(dict(attributes=attrs,indices=self.buffer(indices,True),material=self.palette.index(name)))
        self.data['meshes'].append(dict(primitives=parts))
        return len(self.data['meshes'])-1

    def node(self, name, shape, xyz, parent=None, yaw=0):
        i=len(self.data['nodes'])
        node=dict(name=name,translation=xyz)
        if yaw:
            node.update(rotation=[0,sin(yaw/2),0,cos(yaw/2)])
        if shape is not None:
            node.update(mesh=shape if isinstance(shape,int) else self.mesh(shape))
        self.data['nodes'].append(node)
        if parent is None:
            self.data['scenes'][0]['nodes'].append(i)
        else:
            self.data['nodes'][parent].setdefault('children',[]).append(i)
        return i

    def write(self, path):
        self.data['buffers']=[dict(byteLength=len(self.blob))]
        raw=json.dumps(self.data,separators=(',',':')).encode()
        raw+=b' '*(-len(raw)%4)
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(pack('<4sIII4s',b'glTF',2,28+len(raw)+len(self.blob),len(raw),b'JSON')
                         +raw+pack('<I4s',len(self.blob),b'BIN\0')+self.blob)
