"""Check both sampling_lab outputs against analytical moments and each other.

These thresholds gate the built-in signals, not arbitrary scene radiance.
The convergence slope uses the full fixed-sample sweep in log space.
"""
import argparse
import csv
import json
import math
from pathlib import Path
from statistics import fmean

SEQUENCES = ("Pcg", "OwenSobol", "Stbn", "ZPlusPlus")
SPP = (1, 2, 4, 8, 16, 64, 256)
SIGNALS = ("all", "checker", "line", "power", "triangle", "hdr")
REUSE = {
    "restir": ("Initial", "DI", "GI", "PT", "EnhancedFixed", "Enhanced"),
    "ablation": ("Local", "ReplayPT", "Full", "NoPairs", "NoFootprints", "NoForcedNEE",
                 "NoAlternate", "NoRGB", "NoSuppression", "Compact"),
}
BASE = ("bias", "rmse", "static_rms", "motion_rms")


def metrics(row, columns):
    out = {k: float(row[k]) for k in columns}
    if not all(math.isfinite(v) and (k == "bias" or v >= 0) for k, v in out.items()):
        raise ValueError(f"non-finite or negative metric: {out}")
    if abs(out["bias"]) > out["rmse"] + 1e-8:
        raise ValueError("bias exceeds RMS error")
    if "variance" in out and not math.isclose(
            out["rmse"] ** 2, out["variance"] + out["bias"] ** 2,
            rel_tol=1e-6, abs_tol=1e-8):
        raise ValueError(f"inconsistent second moment: {out}")
    return out


def convergence(values):
    if len(values) != len(SPP) or not all(math.isfinite(v) and v > 0 for v in values):
        raise ValueError("expected a complete positive aggregate RMSE curve")
    xs = list(map(math.log, SPP))
    ys = list(map(math.log, values))
    mx, my = fmean(xs), fmean(ys)
    slope = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sum((x - mx)**2 for x in xs)
    if slope > -0.4 or values[-1] > values[0] / 8:
        raise ValueError(f"poor convergence: slope={slope} RMSE={values}")
    return slope


def load(folder):
    data = {}
    for name in ("quality", *REUSE):
        with (folder / (name + ".csv")).open(encoding="utf8", newline="") as source:
            for row in csv.DictReader(source):
                if name == "quality":
                    key = (row["sequence"], row["mode"], int(row["spp"]), row["signal"])
                    fields = BASE + ("variance", "mae", "max_error")
                    if row["signal"] == "all":
                        fields += ("low_frequency", "peak_bin")
                else:
                    key = (name, row["case"])
                    fields = BASE + ("motion_rmse",)
                if key in data:
                    raise ValueError(f"duplicate {key}")
                data[key] = metrics(row, fields)
    expected = {(seq, mode, n, signal) for seq in SEQUENCES for signal in SIGNALS
                for mode, counts in (("fixed", SPP), ("adaptive", (4,))) for n in counts}
    expected.update((name, case) for name, cases in REUSE.items() for case in cases)
    if data.keys() != expected:
        raise ValueError(f"unexpected case matrix: {data.keys() ^ expected}")
    return data


def compare(left, right, tolerance):
    if not math.isfinite(tolerance) or tolerance < 0 or not left or left.keys() != right.keys():
        raise ValueError("invalid tolerance or unmatched samples")
    maximum = 0.
    for key, row in left.items():
        for field, value in row.items():
            delta = abs(value - right[key][field])
            if not math.isfinite(delta) or delta > tolerance:
                raise ValueError(f"backend discrepancy {key} {field}: {delta}")
            maximum = max(maximum, delta)
    return maximum


def summarize(data):
    result = {}
    for seq in SEQUENCES:
        last = [data[seq, "fixed", 256, signal] for signal in SIGNALS]
        worst = max(abs(x["bias"]) for x in last)
        if worst > .01:
            raise ValueError(f"{seq}: large bias at 256 samples: {worst}")
        curve = [data[seq, "fixed", n, "all"]["rmse"] for n in SPP]
        result[seq] = dict(slope=convergence(curve), rmse=curve,
                           variance_256=last[0]["variance"], abs_bias_max=worst)
    for name in REUSE:
        for case in REUSE[name]:
            row = data[name, case]
            if abs(row["bias"]) > .05 or max(row["rmse"], row["motion_rmse"]) > .6:
                raise ValueError(f"excessive estimator error: {name} {case} {row}")
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("dx12", type=Path)
    p.add_argument("vulkan", type=Path)
    p.add_argument("--tolerance", type=float, default=1e-5)
    args = p.parse_args()
    dx, vk = load(args.dx12), load(args.vulkan)
    print(json.dumps(dict(dx12=summarize(dx), vulkan=summarize(vk), cases=len(dx),
                          max_difference=compare(dx, vk, args.tolerance)), indent=2))


if __name__ == "__main__":
    main()
