"""Compare a pair of query_flight logs with matching Nsight counter exports."""
import argparse
from itertools import groupby
import json
import math
from pathlib import Path
import re
import sqlite3
from contextlib import closing

import query_regression as regression

EXTENTS = {"720p": (1280, 720), "1080p": (1920, 1080), "1440p": (2560, 1440), "4k": (3840, 2160)}
SCENARIOS = ("flight", "mixed", "sparse", "pressure")


def replay(log, resolution, scenario, fixed=False):
    """Reject logs from another camera or budget before comparing timings."""
    lines = [s for s in log.splitlines() if s.startswith("extent=")]
    options = [s for s in log.splitlines() if s.startswith("policy ")]
    if options != (["policy fixed=true transforms=false periodic=false"] if fixed else []):
        raise ValueError("incompatible workload policy")
    w, h = EXTENTS[resolution]
    flags = " ".join(f"{k}={str(k == scenario).lower()}" for k in SCENARIOS[1:])
    pattern = rf"extent={w}x{h} {flags} estimates=([0-9a-f]{{16}}) selected=(\d+) draws=(\d+)"
    match = re.fullmatch(pattern, lines[0]) if len(lines) == 1 else None
    if not match:
        raise ValueError("missing or mismatched flight configuration")
    selected, draws = map(int, match.groups()[1:])
    if selected > w * h or not (2 if fixed else 1) * w * h <= draws <= 2 * w * h:
        raise ValueError("invalid selection count or adaptive budget")
    return dict(estimates=match[1], selected=selected, draws=draws)


def mismatches(row, base, exact):
    # GPU timestamps can feed back into candidate counts. Enforce exact
    # estimator matches only on replays with the same effective budget.
    keys = ["trees", "actor", "hash"]
    if exact:
        keys.extend(("selected", "estimates", "draws"))
    return [k for k in keys if row[k] != base[k]]


CACHE = {
    "GR Active [Throughput %]": "active",
    "L1 Hit Rate [Ratio %]": "l1",
    "L2 Hit Rate [Ratio %]": "l2",
    "SM Issue Active [Throughput %]": "issue",
}
# These three values have a common denominator (peak sustained elapsed).
# They are not percentages of the sum of all stall reasons.
STALLS = {
    f"GPUTrace.PCSampler.tpc__warps_issue_stalled_{reason}.avg.pct_of_peak_sustained_elapsed": field
    for reason, field in [
        ("long_scoreboard_pipe_l1tex", "long_l1tex"),
        ("long_scoreboard_pipe_rtcore", "long_rt"),
        ("short_scoreboard", "short"),
    ]
}


def graphics(lines):
    data = {}
    for line in lines:
        name, _, raw = line.partition("\t")
        if name in STALLS:
            value = float(raw)
            if not 0 <= value <= 100 or STALLS[name] in data:
                raise ValueError(f"invalid or duplicate metric {name}")
            data[STALLS[name]] = value
    if len(data) != len(STALLS):
        raise ValueError("incomplete Graphics PC sampling export")
    return data


def systems(db, start_ms, end_ms):
    """Average device counter samples during the timed part of a single-GPU replay."""
    rows = db.execute("SELECT typeId, metricId, metricName FROM TARGET_INFO_GPU_METRICS")
    ids = [(t, i, CACHE[n]) for t, i, n in rows if n in CACHE]
    if len({t for t, _, _ in ids}) != 1 or len(ids) != len(CACHE) or len({k for _, _, k in ids}) != len(CACHE):
        raise ValueError("expected one GPU with a complete metrics set")
    epoch, = db.execute("SELECT utcEpochNs FROM TARGET_INFO_SESSION_START_TIME").fetchone()
    lo, hi = (t * 1_000_000 - epoch for t in (start_ms, end_ms))
    # Nsight writes this stream in timestamp order. Restrict the scan to
    # the requested replay instead of indexing a multi-gigabyte capture.
    last, = db.execute("SELECT max(rowid) FROM GPU_METRICS").fetchone()

    def lower_bound(t):
        a, b = 1, last + 1
        while a < b:
            mid = (a + b) // 2
            row = db.execute("SELECT timestamp FROM GPU_METRICS WHERE rowid=?", (mid,)).fetchone()
            if not row:
                raise ValueError("expected a contiguous Nsight export")
            if row[0] < t:
                a = mid + 1
            else:
                b = mid
        return a

    if not last or lo >= hi:
        raise ValueError("empty trace interval")
    first = db.execute("SELECT timestamp FROM GPU_METRICS ORDER BY rowid LIMIT 1").fetchone()[0]
    start_row, end_row = lower_bound(lo), lower_bound(hi)
    if lo < first or end_row > last:
        raise ValueError("trace does not cover the timed frames")
    # Include both full-interval and high-load means. Idle samples can
    # report zero hit rate even if no sector requests were made.
    query = """
        SELECT timestamp, metricId, value FROM GPU_METRICS
        WHERE rowid>=? AND rowid<? AND typeId=? AND metricId IN (?,?,?,?)
        ORDER BY rowid
    """
    fields = {i: k for _, i, k in ids}
    sums = dict.fromkeys(fields.values(), 0.)
    busy = sums.copy()
    count = high = 0
    data = db.execute(query, (start_row, end_row, ids[0][0], *fields))
    for t, group in groupby(data, key=lambda r: r[0]):
        sample = {}
        for _, i, value in group:
            if value is None or not 0 <= value <= 100 or fields[i] in sample:
                raise ValueError("invalid or duplicate GPU counter")
            sample[fields[i]] = value
        if len(sample) != len(fields) or not lo <= t < hi:
            raise ValueError("incomplete or unordered counter stream")
        count += 1
        for name, value in sample.items():
            sums[name] += value
        if sample["active"] >= 95:
            high += 1
            for name, value in sample.items():
                busy[name] += value
    if count < 2 or high == 0:
        raise ValueError("no representative GPU samples")
    result = {k: v / count for k, v in sums.items()}
    result.update({f"busy_{k}": v / high for k, v in busy.items()})
    return dict(result, samples=count, busy_samples=high)


def regressions(row, base, slowdown, points, growth, exact=False):
    failures = mismatches(row, base, exact)
    failures += [k for k in ("gpu", "p95", "p99") if row[k] > base[k] * (1 + slowdown)]
    if row["fps"] * (1 + slowdown) < base["fps"]:
        failures.append("fps")
    if row["mem"] > base["mem"] + growth:
        failures.append("mem")
    failures += [k for k in ("busy_l1", "busy_l2", "busy_issue") if base[k] - row[k] > points]
    failures += [k for k in STALLS.values() if row[k] - base[k] > points]
    return failures


def measure(db, log, graphics_export, cycles, mode):
    row = regression.parse("flight", log, cycles * 12 - 5, flight_mode=mode)
    times = [int(t) for t in re.findall(r"completed_ms=(\d+)", log)]
    if len(times) != cycles * 12 + 1 or sorted(times) != times:
        raise ValueError("expected time-aligned query_flight log")
    if row["error"] > 1e-5 or row["velocity"] > 0.002:
        raise ValueError("incorrect primary hits or velocity")
    row.update(systems(db, times[regression.WARMUP - 1], times[-1]))
    row.update(graphics(graphics_export))
    return row


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("database", type=Path, help="single-GPU nsys SQLite export")
    p.add_argument("logs", help="prefix before -dx12.log and -vulkan.log")
    p.add_argument("traces", help="prefix before -dx12/ and -vulkan/ Graphics exports")
    p.add_argument("output", type=Path)
    p.add_argument("--baseline", type=Path)
    p.add_argument("--mode", choices=("tlas", "ptlas"), default="tlas")
    p.add_argument("--resolution", choices=EXTENTS, default="1080p")
    p.add_argument("--scenario", choices=SCENARIOS, default="flight")
    p.add_argument("--exact", action="store_true", help="also compare final estimates and adaptive draws")
    p.add_argument("--fixed", action="store_true", help="require two draws per pixel and exact estimates")
    p.add_argument("--cycles", type=int, default=100)
    p.add_argument("--points", type=float, default=3, help="absolute counter regression in percentage points")
    p.add_argument("--slowdown", type=float, default=0.05)
    p.add_argument("--growth-mib", type=float, default=8)
    args = p.parse_args()
    if not 9 <= args.cycles <= 10000 or not all(math.isfinite(t) and t >= 0 for t in
                                                 (args.slowdown, args.points, args.growth_mib)):
        p.error("invalid cycles or regression limits")
    case = f"query_flight {args.mode} {args.resolution} {args.scenario}"
    if args.fixed:
        if args.scenario == "pressure":
            p.error("fixed draws are incompatible with pressure")
        case += " fixed"
        args.exact = True
    ref = None
    if args.baseline:
        report = json.loads(args.baseline.read_text(encoding="utf-8"))
        if report["cycles"] != args.cycles or report["case"] != case:
            p.error("incompatible baseline")
        ref = report["rows"]
    rows, failures = {}, []
    with closing(sqlite3.connect(args.database.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        for api in regression.BACKENDS:
            log = Path(f"{args.logs}-{api}.log").read_text(encoding="utf-8")
            identity = replay(log, args.resolution, args.scenario, args.fixed)
            exports = list(Path(f"{args.traces}-{api}").rglob("GPUTRACE_FRAME.xls"))
            if len(exports) != 1:
                p.error(f"{api}: expected a single Graphics frame export")
            with exports[0].open(encoding="utf-8-sig") as f:
                rows[api] = measure(db, log, f, args.cycles, args.mode)
                rows[api].update(identity)
            if ref:
                for name in regressions(rows[api], ref[api], args.slowdown, args.points, args.growth_mib, args.exact):
                    failures.append(f"{api}: {name} regression")
    for key in mismatches(rows["dx12"], rows["vulkan"], args.exact):
        failures.append(f"{key}: backend mismatch")
    report = dict(case=case, cycles=args.cycles, rows=rows, failures=failures)
    args.output.write_text(json.dumps(report, indent=2), encoding="utf-8")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
