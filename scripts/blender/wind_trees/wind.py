"""Author an editable wind rig entirely from Blender's stock geometry nodes."""

import math
import bpy


def tools(group):
    def wire(target, source):
        if isinstance(source, bpy.types.NodeSocket):
            group.links.new(source, target)
        else:
            target.default_value = source

    def node(kind, label, x, y, **kw):
        obj = group.nodes.new(kind)
        for attr, val in kw.items():
            setattr(obj, attr, val)
        obj.label = label
        obj.location = (x * 205, y * 210)
        obj.width = 166
        return obj

    def scalar(fn, x, y, a, b=None, label=""):
        op = node("ShaderNodeMath", label, x, y, operation=fn)
        wire(op.inputs[0], a)
        if b is not None:
            wire(op.inputs[1], b)
        return op.outputs[0]

    def vector(fn, x, y, a, b, label=""):
        op = node("ShaderNodeVectorMath", label, x, y, operation=fn)
        wire(op.inputs[0], a)
        wire(op.inputs[3 if fn == "SCALE" else 1], b)
        return op.outputs[1 if fn == "DOT_PRODUCT" else 0]

    def read(name, kind, x, y):
        a = node("GeometryNodeInputNamedAttribute", name, x, y, data_type=kind)
        a.inputs["Name"].default_value = name
        return a.outputs["Attribute"]

    def rotate(v, axis, angle, x, y, label):
        rot = node("ShaderNodeVectorRotate", label, x, y, rotation_type="AXIS_ANGLE")
        wire(rot.inputs["Vector"], v)
        wire(rot.inputs["Axis"], axis)
        wire(rot.inputs["Angle"], angle)
        return rot.outputs[0]

    return node, wire, scalar, vector, read, rotate


def wind_graph():
    group = bpy.data.node_groups.new("Breeze  •  anchored stems and blade pivots", "GeometryNodeTree")
    group.is_modifier = True
    group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    for name, default, ceiling, hint in [
        ("Strength", 1.0, 3.0, "Wind amplitude. Zero gives the exact rest mesh"),
        ("Direction", 18.0, 360.0, "Local direction of travel in degrees"),
        ("Flex", 1.0, 3.0, "Trunk and branch compliance"),
        ("Flutter", 1.0, 3.0, "Leaf rotation around its petiole"),
        ("Phase", 0.0, 1.0, "Offset in cycles, useful for linked duplicates"),
        ("Loop frames", 144.0, 1200.0, "Whole number of frames in one period"),
    ]:
        item = group.interface.new_socket(name=name, in_out="INPUT", socket_type="NodeSocketFloat")
        item.default_value = default
        item.min_value = 12.0 if name == "Loop frames" else 0.0
        item.max_value = ceiling
        item.description = hint
    group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")

    node, wire, scalar, vector, read, rotate = tools(group)

    ctrl = node("NodeGroupInput", "Wind controls", -9, 4).outputs
    scene = node("GeometryNodeInputSceneTime", "Timeline", -9, 6)
    frame = scalar("SUBTRACT", -8, 6, scene.outputs["Frame"], 1.0)
    period = scalar("ROUND", -8, 4.8, ctrl["Loop frames"])
    local = scalar("FLOORED_MODULO", -7, 6, frame, period, "Wrap to start")
    t = scalar("DIVIDE", -6, 6, local, period)
    t = scalar("ADD", -5, 6, t, ctrl["Phase"])
    t = scalar("MULTIPLY", -4, 6, t, 2 * math.pi, "Phase in radians")

    pos = node("GeometryNodeInputPosition", "Rest position", -9, 1).outputs["Position"]
    arm = read("blade_rest", "FLOAT_VECTOR", -9, -0.1)
    axis = read("blade_axis", "FLOAT_VECTOR", -9, -2.1)
    drop = read("pendant", "FLOAT", -8, -4.0)
    # Vertices of a blade sample exactly the same moving attachment. Wood
    # samples the same field at its surface. Only the blade then rotates.
    anchor = vector("SUBTRACT", -7, 1, pos, arm, "Blade pivot or wood")
    sep = node("ShaderNodeSeparateXYZ", "Height above root", -6, 1)
    wire(sep.inputs[0], anchor)
    height = scalar("SUBTRACT", -5, 1, sep.outputs[2], 0.18)
    h = scalar("MAXIMUM", -4, 1, height, 0.0, "Pin roots")
    h2 = scalar("MULTIPLY", -3, 1, h, h)
    bend = scalar("MULTIPLY", -2, 1, h2, 0.0024, "Cantilever")
    d = scalar("MULTIPLY", -6, -4, drop, 0.078)
    sway = scalar("ADD", -1, 1, bend, d, "Flexible pendants")
    z = scalar("MULTIPLY", -3, -0.3, h, 0.0038)
    gust = scalar("ADD", -1, -0.3, z, scalar("MULTIPLY", -3, -4, d, 0.43))
    degrees = scalar("RADIANS", -3, 4, ctrl["Direction"])
    along = rotate((1.0, 0.0, 0.0), (0.0, 0.0, 1.0), degrees, -2, 4, "Wind direction")
    across = vector("CROSS_PRODUCT", -1, 4, (0.0, 0.0, 1.0), along)
    distance = vector("DOT_PRODUCT", 0, 4, anchor, along, "Propagation")

    def wave(x, y, harmonic, delay, wavelength, label):
        time = scalar("MULTIPLY", x, y, t, harmonic)
        delay = scalar("MULTIPLY", x, y - 1.3, delay, wavelength)
        phase = scalar("ADD", x + 1, y, time, delay)
        return scalar("SINE", x + 2, y, phase, None, label)

    trunk = wave(1, 6, 1, distance, -0.31, "Prevailing wind")
    lateral = wave(1, 3, 2, distance, -0.52, "Crosswind")
    ripple = wave(1, 0, 5, distance, -1.13, "Short gusts")
    depth = vector("DOT_PRODUCT", 0, -3, anchor, (4.8, -5.04, 3.1))
    blade = wave(1, -3, 13, depth, -1.0, "Leaf flutter")
    small = wave(1, -6, 21, depth, 0.74, "Turbulence")

    x = scalar("MULTIPLY", 4, 6, trunk, sway)
    side = scalar("MULTIPLY", 4, 3, lateral, sway)
    y = scalar("MULTIPLY", 5, 3, side, 0.39)
    x = scalar("ADD", 6, 6, x, scalar("MULTIPLY", 4, 0, ripple, gust))
    axis_x = vector("SCALE", 7, 6, along, x)
    axis_y = vector("SCALE", 7, 3, across, y)
    offset = vector("ADD", 8, 5, axis_x, axis_y)
    gain = scalar("MULTIPLY", 8, 2, ctrl["Strength"], ctrl["Flex"])
    offset = vector("SCALE", 9, 5, offset, gain, "Deform stem and attachment")

    angle = scalar("ADD", 5, -3, blade, scalar("MULTIPLY", 4, -6, small, 0.42))
    angle = scalar("MULTIPLY", 6, -3, angle, 0.24)
    angle = scalar("MULTIPLY", 7, -3, angle, ctrl["Flutter"])
    angle = scalar("MULTIPLY", 8, -3, angle, ctrl["Strength"])
    moving = rotate(arm, axis, angle, 9, -2, "Rotate without stretching blade")
    delta = vector("SUBTRACT", 10, -2, moving, arm)
    net = vector("ADD", 11, 3, offset, delta, "Combine deformation")
    warp = node("GeometryNodeSetPosition", "One persistent topology", 12, 5)
    wire(warp.inputs["Geometry"], ctrl["Geometry"])
    wire(warp.inputs["Offset"], net)
    sink = node("NodeGroupOutput", "Animated mesh", 13, 5)
    wire(sink.inputs["Geometry"], warp.outputs["Geometry"])
    return group


def attach(obj, group, kind):
    mod = obj.modifiers.new("Breeze  /  wind and flutter", "NODES")
    mod.node_group = group
    flex, flutter, phase = {
        "Oak": (0.82, 1.1, 0.01),
        "Pine": (0.59, 0.46, 0.67),
        "Willow": (1.12, 1.24, 0.27),
    }[kind]
    controls = {
        "Strength": 1.0,
        "Direction": 18.0,
        "Flex": flex,
        "Flutter": flutter,
        "Phase": phase,
        "Loop frames": 144.0,
    }
    return set_inputs(mod, controls)


def set_inputs(mod, controls):
    group = mod.node_group
    for item in group.interface.items_tree:
        if item.name in controls:
            if hasattr(mod, "properties"):
                getattr(mod.properties.inputs, item.identifier).value = controls[item.name]
            else:
                mod[item.identifier] = controls[item.name]
    return mod


def growth_graph():
    """Seed shape variation in rest space. A leaf moves from its own pivot."""
    group = bpy.data.node_groups.new("Habit  •  lean, fork and bough variation", "GeometryNodeTree")
    group.is_modifier = True
    group.interface.new_socket(name="Geometry", in_out="INPUT", socket_type="NodeSocketGeometry")
    for title, kind, default, lo, hi, description in [
        ("Seed", "Int", 741, 0, 999999, "Reproducible shape variation per tree, independent of wind"),
        ("Variation", "Float", 0.74, 0.0, 1.6, "Set to zero for the original growth form"),
        ("Spread", "Float", 1.0, 0.55, 1.65, "Width of the crown and spread of the branches"),
        ("Height", "Float", 1.0, 0.6, 1.45, "Stem height, measured from the root collar"),
    ]:
        item = group.interface.new_socket(name=title, in_out="INPUT", socket_type="NodeSocket" + kind)
        item.default_value = default
        item.min_value = lo
        item.max_value = hi
        item.description = description
    group.interface.new_socket(name="Geometry", in_out="OUTPUT", socket_type="NodeSocketGeometry")
    node, wire, scalar, vector, read, rotate = tools(group)
    ctrl = node("NodeGroupInput", "Individual growth", -10, 3).outputs
    pos = node("GeometryNodeInputPosition", "Rest position", -10, 0).outputs[0]
    arm = read("blade_rest", "FLOAT_VECTOR", -10, -1)
    anchor = vector("SUBTRACT", -8, 0, pos, arm, "Stem or blade base")
    xyz = node("ShaderNodeSeparateXYZ", "Height above soil", -7, 0)
    wire(xyz.inputs[0], anchor)
    z = scalar("SUBTRACT", -6, 0, xyz.outputs[2], 0.12)
    h = scalar("MAXIMUM", -5, 0, z, 0.0, "Keep root ball fixed")
    mask = scalar("MULTIPLY", -4, 0, h, 0.39)
    mask = scalar("MINIMUM", -3, 0, mask, 1.0, "Full variation at crown")
    # Sampling seeded offsets with an explicit ID avoids a different noise
    # volume per vertex and keeps duplicate trees stable between frames.
    offset = node("FunctionNodeRandomValue", "Seeded noise origin", -8, 4, data_type="FLOAT_VECTOR")
    wire(offset.inputs[0], (-90.0, -90.0, -90.0))
    wire(offset.inputs[1], (90.0, 90.0, 90.0))
    wire(offset.inputs["ID"], ctrl["Seed"])
    wire(offset.inputs["Seed"], 73)
    space = vector("ADD", -6, 4, anchor, offset.outputs[0], "Stable throughout the animation")

    def warp(scale, gain, y, tag):
        tex = node("ShaderNodeTexNoise", tag, -5, y, noise_dimensions="3D")
        wire(tex.inputs["Vector"], space)
        wire(tex.inputs["Scale"], scale)
        wire(tex.inputs["Detail"], 1.15)
        wire(tex.inputs["Roughness"], 0.44)
        center = vector("SUBTRACT", -4, y, tex.outputs["Color"], (0.5, 0.5, 0.5))
        return vector("MULTIPLY", -3, y, center, gain)

    profile = warp(0.188, (2.08, 2.14, 1.91), 6, "Trunk lean and asymmetry")
    local = warp(0.576, (0.355, 0.37, 0.34), 3, "Individual boughs")
    deform = vector("ADD", -2, 5, profile, local)
    deform = vector("SCALE", -1, 5, deform, ctrl["Variation"])
    stretch = node("ShaderNodeCombineXYZ", "Growth ratios", -5, -1.5)
    for i in range(3):
        wire(stretch.inputs[i], ctrl["Height" if i == 2 else "Spread"])
    scale = vector("SUBTRACT", -4, -1.5, stretch.outputs[0], (1.0, 1.0, 1.0))
    scale = vector("MULTIPLY", -2, -1.5, anchor, scale)
    amount = vector("ADD", 0, 4, deform, scale)
    amount = vector("SCALE", 1, 4, amount, mask)
    set_pos = node("GeometryNodeSetPosition", "Change habit, keep topology", 2, 4)
    wire(set_pos.inputs["Geometry"], ctrl["Geometry"])
    wire(set_pos.inputs["Offset"], amount)
    sink = node("NodeGroupOutput", "New rest pose", 3, 4)
    wire(sink.inputs["Geometry"], set_pos.outputs["Geometry"])
    return group


def grow_shape(obj, group, seed, variation):
    mod = obj.modifiers.new("Habit  /  individual shape", "NODES")
    mod.node_group = group
    return set_inputs(mod, {"Seed": seed, "Variation": variation, "Spread": 1.0, "Height": 1.0})


def follow(part, trunk):
    """One control surface on the trunk. No executable driver expressions."""
    part.parent = trunk
    for dst, src in zip(part.modifiers, trunk.modifiers):
        for item in src.node_group.interface.items_tree:
            if item.in_out != "INPUT" or item.socket_type == "NodeSocketGeometry":
                continue
            origin = getattr(src.properties.inputs, item.identifier)
            dest = getattr(dst.properties.inputs, item.identifier)
            driver = dest.driver_add("value").driver
            driver.type = "AVERAGE"
            v = driver.variables.new()
            v.name = "setting"
            v.type = "SINGLE_PROP"
            v.targets[0].id = trunk
            v.targets[0].data_path = origin.path_from_id("value")
        dst.show_expanded = False
