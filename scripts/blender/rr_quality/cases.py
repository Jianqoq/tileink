"""Coordinates are half-open rectangles from the upper left, at native 1080p."""
from pathlib import Path

SIZE = (1920, 1080)
BOUNCES = 6
RUN_FRAMES = 30
CYCLES_SPP = 4096
REFERENCE_OVERRIDES = {"automotive": {"samples": 8192, "seed": 42, "depth": "32"}}
SAMPLES = (1, 4)
BACKENDS = ("dx12", "vulkan")

# The view and geometry are constant wherever frames share a pose.
def pose_id(name, frame):
    if name == "relight":
        return 11 if 11 <= frame < 23 else 24
    if name == "grove":
        return min(26, max(24, frame))
    if name in ("courtyard", "mirror_pan", "mirror_ink", "window_pan", "window_drift",
                "glass_gallery", "glass_distance"):
        return min(24, frame)
    return 24


FRAMES = {
    "wires": (1, 8, 24, RUN_FRAMES),
    "grove": (1, 8, 24, 25, 26, RUN_FRAMES),
    "courtyard": (23, 24, RUN_FRAMES),
    "studio": (8, 24, RUN_FRAMES),
    "sign": (8, 24, RUN_FRAMES),
    "relight": (10, 11, 12, 18, 22, 23, 24, RUN_FRAMES),
    "covered": (8, 24, RUN_FRAMES),
    "glazing": (8, 24, RUN_FRAMES),
    "window_pan": (23, 24, RUN_FRAMES),
    "window_drift": (23, 24, RUN_FRAMES),
    "glass_gallery": (23, 24, RUN_FRAMES),
    "glass_distance": (23, 24, RUN_FRAMES),
    "mirror_pan": (23, 24, RUN_FRAMES),
    "mirror_ink": (23, 24, RUN_FRAMES),
    "glossy_pair": (8, 24, 29, RUN_FRAMES),
    "glossy_arc": (8, 24, 29, RUN_FRAMES),
    "point_pair": (8, 24, 29, RUN_FRAMES),
    "point_arc": (8, 24, 29, RUN_FRAMES),
    "housing": (8, 24, RUN_FRAMES),
    "fixture_side": (8, 24, RUN_FRAMES),
    "fixture_normal": (8, 24, RUN_FRAMES),
    "thicket": (8, 24, RUN_FRAMES),
    "automotive": (24, RUN_FRAMES),
}
POSES = {name: {f: pose_id(name, f) for f in frames} for name, frames in FRAMES.items()}

REGIONS = {
    "automotive": dict(windshield=(944, 528, 1248, 624),
                       seat_through_glass=(959, 540, 1023, 620),
                       upper_windshield=(1098, 463, 1170, 479),
                       front_joint=(1180, 526, 1300, 622),
                       rear_joint_left=(561, 447, 597, 463),
                       rear_joint_right=(782, 409, 809, 425),
                       rear_flat=(630, 432, 735, 450),
                       side_window=(600, 519, 699, 566),
                       mirror_housing=(644, 577, 832, 663)),
    "wires": {f"{side}_{label}": (x, y, x+852, y+232)
              for side, x in (("sky", 55), ("wall", 1018))
              for label, y in zip(("035", "065", "125", "250"), (43, 295, 547, 799))},
    "grove": dict(silhouette=(116, 16, 1780, 300), layers=(315, 295, 1440, 675),
                  shade=(92, 681, 1828, 1016)),
    "courtyard": dict(metal=(722, 325, 1198, 742), shadows=(330, 620, 770, 1002),
                      contact=(840, 698, 1364, 846), beam=(170, 249, 604, 530),
                      reflection=(642, 890, 1275, 1078), slats=(685, 117, 1212, 294)),
    "glazing": dict(single_pane=(88, 60, 921, 1010), double_pane=(1000, 60, 1832, 1010),
                    reflected_rail=(120, 602, 1760, 650), clear_sky=(245, 118, 401, 434)),
    "window_pan": dict(through_folds=(228, 168, 1680, 458),
                       reflected_grille=(228, 622, 1680, 916),
                       layer_boundary=(224, 494, 1680, 581),
                       frame_edge=(96, 140, 176, 940)),
    "glass_gallery": dict(left=(164, 227, 622, 448), middle=(734, 227, 1186, 448),
                          grille_left=(164, 270, 622, 448), grille_middle=(734, 270, 1186, 448),
                          grille_right=(1298, 270, 1756, 448),
                          right=(1298, 227, 1756, 448), ceramics=(161, 482, 1758, 804),
                          jamb=(636, 223, 715, 834)),
    "glass_distance": dict(left=(803, 479, 900, 524), middle=(912, 479, 1008, 524),
                           grille_left=(803, 490, 900, 524), grille_middle=(912, 490, 1008, 524),
                           grille_right=(1020, 490, 1117, 524),
                           right=(1020, 479, 1117, 524), ceramics=(804, 528, 1116, 596),
                           jamb=(897, 480, 913, 600)),
    "mirror_pan": dict(reflected_bars=(370, 400, 1540, 685),
                       deep_reflection=(380, 690, 1540, 850),
                       surface_marks=(682, 192, 1250, 347),
                       frame_edge=(96, 134, 180, 947)),
    "glossy_pair": dict(double_reflection=(1130, 600, 1199, 648),
                        adjacent_finish=(1161, 551, 1216, 589),
                        direct_glints=(1011, 663, 1121, 709)),
    "glossy_arc": dict(inner_streak=(790, 150, 924, 366),
                       dark_finish=(684, 201, 756, 306),
                       bright_edge=(634, 15, 739, 131)),
    "sign": dict(lamp=(942, 446, 978, 468), pool=(951, 494, 969, 510),
                 falloff=(912, 474, 1008, 544), unlit_side=(1028, 494, 1046, 510)),
    "fixture_side": dict(side=(967, 513, 975, 528), support=(978, 519, 988, 523),
                          panel=(948, 517, 960, 525), wall=(997, 513, 1009, 528)),
    "housing": dict(umbra=(983, 514, 993, 522), lit_paint=(983, 501, 993, 509),
                    shadow_edge=(978, 504, 1016, 532), bracket=(947, 508, 973, 525)),
    "studio": dict(glass=(115, 334, 651, 906), chrome=(687, 335, 1232, 905),
                   satin=(1266, 335, 1811, 904), rails=(82, 40, 1811, 240)),
    "thicket": dict(gaps=(100, 48, 1820, 355), backlit=(132, 330, 844, 856),
                    shade=(1033, 387, 1765, 922), ground=(425, 917, 1496, 1065)),
}


REGIONS["covered"] = dict(REGIONS["sign"], cover=(943, 459, 977, 468))
REGIONS["mirror_ink"] = dict(REGIONS["mirror_pan"], luminous_arcs=(648, 407, 1272, 725))
REGIONS["relight"] = dict(REGIONS["sign"], distant_rails=(1152, 175, 1432, 322))
REGIONS["fixture_normal"] = dict(REGIONS["fixture_side"])
REGIONS["point_pair"] = dict(REGIONS["glossy_pair"])
REGIONS["point_arc"] = dict(REGIONS["glossy_arc"],
                            streak_falloff=(835, 202, 872, 242))
LIGHT_CASES = ("sign", "covered", "housing", "fixture_side", "fixture_normal", "relight")

REGIONS["window_drift"] = REGIONS["window_pan"].copy()
LOCAL_CASES = (*LIGHT_CASES, "glazing", "window_pan", "window_drift", "glass_gallery", "glass_distance",
               "mirror_pan", "mirror_ink", "glossy_pair", "glossy_arc",
               "point_pair", "point_arc")


def ref_name(name, frame):
    return f"{name}-{POSES[name][frame]:02d}.exr"


def select_cases(selection=None, *, baking=False, folder=Path(__file__).resolve().parent):
    """An absent local fixture is optional only for an implicit selection."""
    names = list(POSES if selection is None else selection)
    for name in LOCAL_CASES:
        if name in names and not baking:
            paths = {folder / "reference" / ref_name(name, frame) for frame in POSES[name]}
            missing = sorted(p for p in paths if not p.is_file())
            if missing:
                if len(missing) != len(paths):
                    raise FileNotFoundError(f"Incomplete RR reference set: {missing}")
                if selection is not None:
                    raise FileNotFoundError(f"Local RR reference missing: {missing[0]}")
                names.remove(name)
    if "automotive" not in names:
        return names
    files = [folder / "automotive.blend"]
    if not baking:
        files.append(folder / "reference" / ref_name("automotive", 24))
    missing = [p for p in files if not p.is_file()]
    if missing:
        if selection is not None or len(missing) != len(files):
            raise FileNotFoundError("Local automotive fixture missing: " + ", ".join(map(str, missing)))
        names.remove("automotive")
    return names
