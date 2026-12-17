"""Serial GPU stress matrix. Build the release examples once for each backend.

Pass separate --dx12 and --vulkan executable directories. The Rust programs
check hit IDs, motion or membership after timing. This runner checks coverage,
quantiles and cross-backend agreement without averaging together the layouts.
"""
import argparse
import json
import math
from pathlib import Path
import re
import subprocess
import sys

from query_regression import measurement_environment, WARMUP

# None means the example emits both layouts in one process.
CASES = {
    "moving": ("query_stress", "1000000 1 1000000 1920 resident {mode}"),
    "canopy": ("query_canopy", "1920 resident"),
    "flight": ("query_flight", "{mode}"),
    "membership": ("query_churn", ""),
    "primary4k": ("query_stress", "100000 1 1024 3840 compact {mode}"),
    "flight4k": ("query_flight", "{mode} 4k"),
}
LAYOUTS = {"tlas": "Standard", "ptlas": "Partitioned"}


def collect(log, layouts, samples):
    trace = None
    detail = {}
    rows = {}
    for line in log.splitlines():
        if line.startswith("gpu_trace="):
            if trace is not None:
                raise ValueError("unmatched frame trace")
            trace = json.loads(line[10:])
        if line.startswith(("velocity=", "material_hash=")):
            fields = dict(re.findall(r"(\w+)=(\S+)", line))
            if detail.keys() & fields.keys():
                raise ValueError("duplicate primary check")
            detail.update(fields)
            continue
        first = line.partition(" ")[0]
        if first not in LAYOUTS.values():
            continue
        if first in rows or not trace or len(trace) != samples:
            raise ValueError(f"duplicate or incomplete {first}")
        if not all(math.isfinite(v) and v > 0 for v in trace):
            raise ValueError("invalid GPU frame")
        trace.sort()
        fields = dict(re.findall(r"(\w+)=(\S+)", line))
        row = {k: float(fields[k]) for k in ("fps", "gpu", "p95", "p99", "mem")}
        if any(not math.isfinite(v) or v <= 0 for v in row.values()):
            raise ValueError("missing timing or VRAM")
        for field, rank in (("gpu", 50), ("p95", 95), ("p99", 99)):
            expected = trace[math.ceil(samples * rank / 100) - 1]
            if abs(row[field] - expected) > 6e-6:
                raise ValueError(f"inconsistent {field}")
        row.update(maximum=trace[-1], samples=samples, **detail)
        detail.clear()
        for k in ("error", "velocity", "hits", "trees", "actor", "hash", "tris"):
            if k in fields:
                row[k] = fields[k]
        if not (int(row.get("hits", 0)) > 0 or
                (int(row.get("trees", 0)) > 0 and int(row.get("actor", 0)) > 0)):
            raise ValueError("no verified hits")
        for k, limit in (("error", 1e-5), ("velocity", .002), ("position", 1e-5)):
            if not 0 <= float(row.get(k, 0)) <= limit:
                raise ValueError(f"invalid {k}")
        rows[first] = row
        trace = None
    if set(rows) != set(layouts) or trace is not None or detail:
        raise ValueError(f"expected {layouts}, got {rows.keys()}")
    return rows


def verify(rows, cases):
    for name in cases:
        group = [rows[f"{api}/{name}/{layout}"] for api in ("dx12", "vulkan")
                 for layout in LAYOUTS.values()]
        if name.startswith("flight"):
            required = {"trees", "actor", "hash", "error", "velocity"}
        elif name == "membership":
            required = {"hits"}
        else:
            required = {"hits", "tris", "hash", "error"}
            if name == "canopy":
                required.add("velocity")
            if name == "primary4k":
                required.update(("velocity", "position", "material_hash"))
        for row in group:
            if not required <= row.keys():
                raise ValueError(f"{name}: missing {required - row.keys()}")
        for key in ("hits", "actor", "trees", "tris", "material_hash"):
            if len({row.get(key) for row in group}) != 1:
                raise ValueError(f"{name}: different {key}")
        if name != "membership":
            for a, b in (group[:2], group[2:]):
                if a["hash"] != b["hash"]:
                    raise ValueError(f"{name}: inconsistent structure hits")
        # primary4k hashes contain floating-point motion. The independent
        # reference tests and the membership check above still apply.
        if name not in ("membership", "primary4k") and group[0]["hash"] != group[2]["hash"]:
            raise ValueError(f"{name}: inconsistent backend hits")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dx12", required=True, type=Path)
    parser.add_argument("--vulkan", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--cycles", type=int, default=84)
    parser.add_argument("--case", action="append", choices=CASES)
    args = parser.parse_args()
    if not 1 <= args.cycles <= 10000:
        parser.error("expected 1..10000 cycles")
    args.output.mkdir(parents=True, exist_ok=True)
    rows = {}
    cases = args.case or CASES.keys()
    env = measurement_environment(args.cycles)
    for case in cases:
        program, cmd = CASES[case]
        for api, folder in (("dx12", args.dx12), ("vulkan", args.vulkan)):
            app = folder / (program + (".exe" if sys.platform == "win32" else ""))
            for mode in LAYOUTS if "{mode}" in cmd else [None]:
                out = args.output / f"{api}-{case}-{mode or 'both'}.log"
                with out.open("wb") as log:
                    subprocess.run([app, *cmd.format(mode=mode).split()], env=env,
                                   stdout=log, stderr=subprocess.STDOUT, check=True)
                expected = [LAYOUTS[mode]] if mode else list(LAYOUTS.values())
                for layout, row in collect(out.read_text(encoding="utf8"), expected,
                                           args.cycles * 12 + 1 - WARMUP).items():
                    key = f"{api}/{case}/{layout}"
                    rows[key] = row
                    print(key, row["gpu"], row["p99"], flush=True)
        verify(rows, [case])
    (args.output / "scale.json").write_text(json.dumps(rows, indent=2), encoding="utf8")


if __name__ == "__main__":
    main()
