"""Tileink Fluid. GPU river solver, supplied as a trusted Blender pose provider."""
from dataclasses import dataclass
import math
from pathlib import Path

import numpy as np


@dataclass(frozen=True)
class Settings:
    mode: str = "SWE_PBF"
    cell: float = 0.65
    depth: float = 0.7
    velocity: tuple = (0., 0.)
    gravity: float = 9.81
    iterations: int = 3
    pressure_iterations: int = 16
    band: int = 3
    flip: float = 0.94
    tint: tuple = (0.049, 0.08, 0.062)
    foam_color: tuple = (0.525, 0.623, 0.652)
    ior: float = 1.333
    roughness: float = 0.055
    transmission: float = 0.87

    def __post_init__(self):
        if self.mode not in ("SWE_PBF", "FLIP_APIC"):
            raise ValueError("Unknown fluid mode")
        if not (0.01 <= self.cell <= 100 and 0 < self.depth <= 100 and 0 < self.gravity <= 100
                and 1 <= self.iterations <= 12 and 1 <= self.pressure_iterations <= 128
                and 2 <= self.band <= 12 and 0 <= self.flip <= 1 and 1 <= self.ior <= 3
                and len(self.velocity) == 2 and len(self.tint) == len(self.foam_color) == 3
                and all(0 <= x <= 1 for x in (*self.tint, *self.foam_color, self.transmission, self.roughness))
                and all(math.isfinite(x) for x in self.velocity)):
            raise ValueError("Invalid fluid grid, iteration count or material")


def field(mesh, name, fallback):
    attr = mesh.attributes.get(name)
    vector = isinstance(fallback, tuple)
    values = np.empty((len(mesh.vertices), 3) if vector else len(mesh.vertices), "f")
    if attr is None:
        values[:] = fallback
    else:
        if attr.domain != "POINT" or attr.data_type != ("FLOAT_VECTOR" if vector else "FLOAT"):
            raise ValueError(f"Expected point data for {name}")
        attr.data.foreach_get("vector" if vector else "value", values.ravel())
    if not np.isfinite(values).all():
        raise ValueError(f"Invalid values for {name}")
    return values


def rasterize(mesh, cells, fields, width, height):
    """Rasterize in batches, including the interior of sparsely tessellated reaches."""
    triangles = np.empty((len(mesh.loop_triangles), 3), np.int32)
    mesh.loop_triangles.foreach_get("vertices", triangles.ravel())
    result = np.zeros((height, width, fields.shape[1]), "f")
    # Sample the cell centre. Keep vertex samples for channels narrower than
    # a cell. Triangles lying entirely between centres cost no expansion.
    ix, iy = cells.astype(np.int32).T
    result[iy, ix] = fields
    for start in range(0, len(triangles), 65536):
        tri = triangles[start:start+65536]
        p = cells[tri]
        lo = np.ceil(p.min(1)-.5).astype(np.int32)
        extent = (np.floor(p.max(1)-.5).astype(np.int32)+1-lo).clip(0)
        size = extent[:,0]*extent[:,1]
        offsets = size.cumsum()
        for first in range(0, int(offsets[-1]), 262144):
            idx = np.arange(first, min(first+262144, offsets[-1]))
            face = np.searchsorted(offsets, idx, side="right")
            row, col = np.divmod(idx-offsets[face]+size[face], extent[face,0])
            x, y = lo[face,0]+col, lo[face,1]+row
            a, b, c = p[face].transpose(1,2,0)
            v, u = b-a, c-a
            d = np.array((x+.5,y+.5))-a
            det = v[0]*u[1]-v[1]*u[0]
            valid = abs(det)>1e-12
            det[~valid] = 1.
            t = (d[0]*u[1]-d[1]*u[0])/det
            r = (v[0]*d[1]-v[1]*d[0])/det
            valid &= (t>=0) & (r>=0) & (t+r<=1)
            weights = np.column_stack((1-t-r,t,r))[valid]
            result[y[valid],x[valid]] = np.einsum("ij,ijk->ik", weights, fields[tri[face[valid]]])
    return result


def grid(mesh, cfg):
    """A one-cell halo reflects bank fluxes."""
    xyz = field(mesh, "position", (0., 0., 0.))
    origin = xyz[:, :2].min(0) - cfg.cell
    cells = (xyz[:, :2] - origin) / cfg.cell
    w, h = (int(n) + 2 for n in cells.max(0))
    if w > 16384 or h > 8192 or w*h > 12_000_000:
        raise ValueError("Fluid grid too large, increase cell size")
    depth = field(mesh, "water_depth", cfg.depth).clip(0)
    z = xyz[:, 2]
    flow = field(mesh, "stream_velocity", (*cfg.velocity, 0.))
    foam = field(mesh, "whitewater", 0.).clip(0, 1)
    churn = field(mesh, "turbulence", 0.).clip(0, 1)
    data = np.column_stack((z-depth,z,churn,foam,depth,depth*flow[:,0],depth*flow[:,1],foam))
    texels = rasterize(mesh, cells, data, w, h)
    return xyz, origin, (w,h), texels[:,:,:4], texels[:,:,4:]


def dispatch(program, source, entry, extent, reads, target, packed=False):
    bindings = list(reads.items())
    head = ''.join(f'Texture2D<float4> {name} : register(t{i});\n'
                   for i, (name, _) in enumerate(bindings))
    head += 'cbuffer controls : register(b%d) { float4 clockData; };\n' % len(bindings)
    bindings.append(("controls", program.uniform))
    fmt = "rgba8" if packed else "rgba32f"
    head += f'#ifdef __spirv__\n[[vk::image_format("{fmt}")]]\n#endif\n'
    head += f'RWTexture2D<float4> dst : register(u{len(bindings)});\n'
    program.dispatch(head + source, entry, (8, 8, 1), tuple((n+7)//8 for n in extent)+(1,),
                     bindings, ("dst", target))


def shader(name):
    return Path(__file__).with_name(name+".hlsl").read_text(encoding="utf8")


def material_grid(xyz, origin, size, bed, cfg):
    """Spend texels where the rest mesh resolves detail and aerates.

    The same monotone transform provides vertex UVs and its inverse provides
    simulation coordinates. Fixed at bind time, independent of camera and flow.
    """
    coords = (xyz[:,:2] - origin) / cfg.cell
    w, h = size
    x, y = coords.astype(np.int32).T
    population = np.bincount(y*w+x, minlength=w*h)
    weight = population[y*w+x] * (.3 + bed[y,x,2] + bed[y,x,3])
    limit = (2560,3584) if cfg.mode == "FLIP_APIC" else (1536,2304)
    extent = tuple(min(hi, max(64, n*4)) for n,hi in zip(size,limit))
    uv = np.empty_like(coords)
    inverse = np.zeros((1,max(extent),4), "f")
    for axis, (indices,n,pixels) in enumerate(zip((x,y), size, extent)):
        mass = np.bincount(indices, weights=weight, minlength=n)
        for _ in range(3):
            mass = np.convolve(mass, [.25,.5,.25], mode="same")
        allocation = .3/n + .7*mass/mass.sum()
        edges = np.concatenate(([0.], allocation.cumsum()))
        uv[:,axis] = np.interp(coords[:,axis], np.arange(n+1), edges)
        inverse[0,:pixels,axis] = np.interp((np.arange(pixels)+.5)/pixels, edges, np.arange(n+1))
    return uv, extent, inverse


def build(program, mesh, cfg, dt, prepared, optics_grid):
    xyz, origin, (w, h), bed, water = prepared
    wet = np.flatnonzero(water[:, :, 0].ravel() > 0.001)
    if not len(wet):
        raise ValueError("The river has no wet cells")
    # Only wet columns own particles. The index texture supplies an O(1)
    # stencil lookup for both particle solvers.
    film = cfg.mode == "FLIP_APIC"
    layers = cfg.band if film else 2
    stride = max(256, 256*math.ceil(len(wet)/(256*(16384//(layers*4)))))
    rows = math.ceil(len(wet)/stride)
    if stride>16384 or len(wet)>2**24:
        raise ValueError("Too many active fluid columns, increase cell size or reduce band")
    lookup = np.zeros_like(bed)
    lookup.reshape(-1, 4)[wet, 0] = np.arange(1, len(wet)+1)
    cells = np.zeros((rows, stride, 4), "f")
    cells.reshape(-1, 4)[:len(wet), :2] = np.column_stack((wet % w, wet // w))
    domain = program.table(bed)
    rest = program.table(water)
    nsub = max(1, math.ceil(dt*(np.sqrt(cfg.gravity*water[:,:,0].max())+
                   np.max(np.linalg.norm(water[:,:,1:3],axis=2)/np.maximum(.001,water[:,:,0])))/(cfg.cell*.32)))
    if nsub > 64:
        raise ValueError("Fluid timestep exceeds substep limit")
    prefix = f"""
static const int2 dims = int2({w},{h});
static const int pitch = {rows};
static const int stride = {stride};
static const int levels = {layers};
static const float dx = {cfg.cell:.9f};
static const float g = {cfg.gravity:.9f};
static const float2 origin = float2({origin[0]:.9f},{origin[1]:.9f});
static const float flipRatio = {cfg.flip:.9f};
static const float dt = {dt:.10f};
static const float subDt = dt / {nsub};
"""
    q, out = program.state(water)
    for i in range(nsub):
        end = out if i == nsub-1 else program.scratch(w,h)
        dispatch(program, prefix+shader("swe"), "advance", (w,h),
                 dict(bed=domain, rest=rest, water=q), end)
        q = end
    common = dict(bed=domain, water=q, cells=program.table(cells), lookup=program.table(lookup))
    shape = (stride, rows*layers)
    marker = np.zeros((shape[1], shape[0], 4), "f")

    def solve(which, entry, data, dst, size=shape):
        helpers = {
            "pressure": ("boundary",), "divergence": ("forces",),
            "project": ("boundary", "forces"), "gather": ("kernel",), "deposit": ("kernel",)
        }
        code = "".join(shader(name)+"\n" for name in ("particles", *helpers.get(which, ()), which))
        dispatch(program, prefix + code, entry,
                 size, dict(common, **data), dst)

    # Particle positions and velocities persist independently of pose buffers.
    p0, p = program.state(marker)
    v0, v = program.state(np.tile(marker, (4 if film else 1,1,1)))
    if film:
        grid0 = program.scratch(*shape)
        solve("deposit","deposit",dict(pos=p0,vel=v0), grid0)
        pressure = program.scratch(*shape)
        solve("divergence","divergence",dict(grid0=grid0),pressure)
        for _ in range(cfg.pressure_iterations):
            update = program.scratch(*shape)
            solve("pressure","jacobi",dict(pressure=pressure),update)
            pressure = update
        grid1 = program.scratch(*shape)
        solve("project","project",dict(grid0=grid0,pressure=pressure),grid1)
        solve("gather","gather",dict(pos=p0,vel=v0,grid0=grid0,grid1=grid1),v)
        solve("advect","advect",dict(pos=p0,vel=v),p)
    else:
        tmp = program.scratch(*shape)
        solve("predict","predict",dict(pos=p0,vel=v0),tmp)
        for i in range(cfg.iterations):
            lam = program.scratch(*shape)
            solve("density","density",dict(pos=tmp),lam)
            update = p if i == cfg.iterations-1 else program.scratch(*shape)
            solve("correct","correct",dict(pos=tmp,lagrange=lam),update)
            tmp = update
        solve("velocity","velocity",dict(pos=p0,nextPos=p),v)
    surface = program.scratch(w,h)
    solve("surface","reconstruct",dict(pos=p,vel=v),surface,(w,h))
    (mw,mh), inverse, uv = optics_grid
    coordinate_map = program.table(inverse)
    for slot in {o.slot for o in program.outputs}:
        factors = dict(color=[1.,1.,1.], rough=1., metal=0., spec=.5, glass=True,
                       ior=cfg.ior, transmission=1., thickness=1., open_interface=True)
        maps = program.material(slot,mw,mh,base=0,surface=1,transmission=1,normal=2,factors=factors)
        optics = f"""
static const uint2 mapSize = uint2({mw},{mh});
static const float3 tint = float3{cfg.tint};
static const float3 aerated = float3{cfg.foam_color};
static const float clarity = {cfg.transmission:.9f};
static const float rough = {cfg.roughness:.9f};
"""
        dispatch(program, prefix+optics+shader("material"), "optics", (mw,mh),
                 dict(surface=surface,water=q,coordinateMap=coordinate_map,bed=domain),maps,True)
    normals = np.empty_like(xyz)
    mesh.vertex_normals.foreach_get("vector",normals.ravel())
    for out in program.outputs:
        data = np.zeros((out.rows, 512, 4), "f")
        points = data.reshape(-1,2,4)[:len(out.points)]
        points[:,0,:3] = xyz[out.points]
        points[:,1,:3] = normals[out.points]
        points[:,:,3] = uv[out.points]
        dispatch(program,prefix+shader("mesh"),"deform",(256,out.rows),
                 dict(base=program.table(data),surface=surface,water=q,film=maps,coordinateMap=coordinate_map),out.target)


def pose(tileink, obj, graph, cfg, revision):
    """The host owns scheduling. Only the provider knows the physical fields."""
    scene = graph.scene_eval
    dt = scene.render.fps_base / scene.render.fps
    bounds = np.array(obj.bound_box)
    low, high = bounds.min(0), bounds.max(0)
    low[2] -= cfg.cell + .06
    high[2] += cfg.cell + .06

    bind = []

    def coordinates(mesh, xyz):
        prepared = grid(mesh, cfg)
        uv, extent, inverse = material_grid(*prepared[:4], cfg)
        bind.extend((prepared, (extent,inverse,uv)))
        return uv

    return tileink.GpuPose((cfg, dt, revision), (scene.frame_current*dt, 0., 0., 0.), (low,high),
                           lambda program, mesh: build(program, mesh, cfg, dt, *bind),
                           coordinates=coordinates, step=scene.frame_current)


def attach(tileink, obj, cfg=Settings()):
    """Claim a Z-up, local-metre river mesh. Detach using the returned callback."""
    if obj.type != 'MESH':
        raise ValueError("Select a river mesh")
    uid = obj.session_uid

    def provider(evaluated, graph):
        if evaluated.original.session_uid != uid:
            return None
        return pose(tileink, evaluated, graph, cfg, 0)
    tileink.register_pose_provider(provider)

    def detach():
        tileink.unregister_pose_provider(provider)

    return detach


def register():
    from . import addon
    addon.register()


def unregister():
    from . import addon
    addon.unregister()
