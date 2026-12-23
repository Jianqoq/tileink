"""Optional Blender UI. A .blend only stores numeric controls, never programs."""
import sys
import bpy
from bpy.props import EnumProperty, FloatProperty, IntProperty, PointerProperty
from . import Settings, pose


class FluidProperties(bpy.types.PropertyGroup):
    mode: EnumProperty(name="Solver", items=[
        ("OFF", "Off", "Use the object's own material and geometry"),
        ("SWE_PBF", "SWE + PBF", "Shallow water and surface particles"),
        ("FLIP_APIC", "Narrow band FLIP / APIC", "Pressure projection in a surface band"),
    ], default="OFF")
    cell: FloatProperty(name="Cell size (m)", min=.01, max=100, default=.65)
    depth: FloatProperty(name="Default depth (m)", min=.001, max=100, default=.7)
    speed_x: FloatProperty(name="Default X velocity (m/s)", default=0.)
    speed_y: FloatProperty(name="Default Y velocity (m/s)", default=0.)
    band: IntProperty(name="Surface layers", min=2, max=12, default=3)
    iterations: IntProperty(name="Density iterations", min=1, max=12, default=3)
    pressure_iterations: IntProperty(name="Pressure iterations", min=1, max=128, default=16)
    flip: FloatProperty(name="FLIP fraction", min=0, max=1, default=.94)
    ior: FloatProperty(name="IOR", min=1., max=3., default=1.333)
    roughness: FloatProperty(name="Roughness", min=0., max=1., default=.055)
    transmission: FloatProperty(name="Transmission", min=0., max=1., default=.87)
    revision: IntProperty(name="Bind revision", min=0, description="Increment after editing the rest mesh or its attributes")


class TILEINK_PT_fluid(bpy.types.Panel):
    bl_label = "Tileink Fluid"
    bl_space_type = "PROPERTIES"
    bl_region_type = "WINDOW"
    bl_context = "physics"

    @classmethod
    def poll(cls, context):
        return context.object is not None and context.object.type == "MESH"

    def draw(self, context):
        p = context.object.tileink_fluid
        self.layout.prop(p, "mode")
        if p.mode == "OFF":
            return
        if context.scene.render.engine != "TILEINK" or host is None:
            self.layout.label(text="Requires Tileink Renderer 0.1.11", icon="INFO")
        for name in ("cell", "depth", "speed_x", "speed_y"):
            self.layout.prop(p, name)
        if p.mode == "FLIP_APIC":
            for name in ("band", "pressure_iterations", "flip"):
                self.layout.prop(p, name)
        else:
            self.layout.prop(p, "iterations")
        for name in ("ior", "transmission", "roughness", "revision"):
            self.layout.prop(p, name)


host = None


def provider(obj, graph):
    if obj.type != "MESH":
        return None
    # Blender may not copy newly edited custom RNA to an unchanged evaluated mesh.
    p = obj.original.tileink_fluid
    if p.mode == "OFF":
        return None
    cfg = Settings(mode=p.mode, cell=p.cell, depth=p.depth, velocity=(p.speed_x, p.speed_y),
                   iterations=p.iterations, pressure_iterations=p.pressure_iterations,
                   band=p.band, flip=p.flip, ior=p.ior, roughness=p.roughness, transmission=p.transmission)
    return pose(host, obj, graph, cfg, p.revision)


def connect():
    global host
    for name, module in tuple(sys.modules.items()):
        if (name == "tileink" or (name.startswith("bl_ext.") and name.endswith(".tileink"))) and (
                hasattr(module, "GpuPose") and hasattr(module.GpuPose, "coordinates")):
            host = module
            host.register_pose_provider(provider)
            return None
    return 1.0


def register():
    bpy.utils.register_class(FluidProperties)
    bpy.types.Object.tileink_fluid = PointerProperty(type=FluidProperties)
    bpy.utils.register_class(TILEINK_PT_fluid)
    if connect() is not None:
        bpy.app.timers.register(connect, first_interval=1., persistent=True)


def unregister():
    global host
    if bpy.app.timers.is_registered(connect):
        bpy.app.timers.unregister(connect)
    if host is not None:
        host.unregister_pose_provider(provider)
        host = None
    bpy.utils.unregister_class(TILEINK_PT_fluid)
    del bpy.types.Object.tileink_fluid
    bpy.utils.unregister_class(FluidProperties)
