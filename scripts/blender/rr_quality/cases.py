"""Coordinates are half-open rectangles from the upper left, at native 1080p."""
SIZE = (1920, 1080)
BOUNCES = 6
RUN_FRAMES = 30
CYCLES_SPP = 4096
SAMPLES = (1, 4)
BACKENDS = ("dx12", "vulkan")

# The view and geometry are constant wherever frames share a pose.
def pose_id(name, frame):
    if name == "grove":
        return min(26, max(24, frame))
    if name == "courtyard":
        return min(24, frame)
    return 24


FRAMES = {
    "wires": (1, 8, 24, RUN_FRAMES),
    "grove": (1, 8, 24, 25, 26, RUN_FRAMES),
    "courtyard": (23, 24, RUN_FRAMES),
    "studio": (8, 24, RUN_FRAMES),
    "thicket": (8, 24, RUN_FRAMES),
}
POSES = {name: {f: pose_id(name, f) for f in frames} for name, frames in FRAMES.items()}

REGIONS = {
    "wires": {f"{side}_{label}": (x, y, x+852, y+232)
              for side, x in (("sky", 55), ("wall", 1018))
              for label, y in zip(("035", "065", "125", "250"), (43, 295, 547, 799))},
    "grove": dict(silhouette=(116, 16, 1780, 300), layers=(315, 295, 1440, 675),
                  shade=(92, 681, 1828, 1016)),
    "courtyard": dict(metal=(722, 325, 1198, 742), shadows=(330, 620, 770, 1002),
                      contact=(840, 698, 1364, 846), beam=(170, 249, 604, 530),
                      reflection=(642, 890, 1275, 1078), slats=(685, 117, 1212, 294)),
    "studio": dict(glass=(115, 334, 651, 906), chrome=(687, 335, 1232, 905),
                   satin=(1266, 335, 1811, 904), rails=(82, 40, 1811, 240)),
    "thicket": dict(gaps=(100, 48, 1820, 355), backlit=(132, 330, 844, 856),
                    shade=(1033, 387, 1765, 922), ground=(425, 917, 1496, 1065)),
}


def ref_name(name, frame):
    return f"{name}-{POSES[name][frame]:02d}.exr"
