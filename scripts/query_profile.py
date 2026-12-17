"""Export TILEINK_QUERY_PROFILE JSON from query_flight as ordered CSV.

Submission GPU time and CPU completion wait are repeated per row. Do not
sum them. Resource IDs are local to a submission. Rates use logical extents,
not hardware memory transactions.
"""

import argparse
import csv
import json
from pathlib import Path
import sys


def nanoseconds(duration):
    return duration["secs"] * 1_000_000_000 + duration["nanos"]


def resource(binding):
    access = ("R" if binding["read"] else "") + ("W" if binding["write"] else "")
    return f'{binding["index"]}:{binding["kind"]}:{access}:{binding["bytes"]}'


def rows(captures):
    for frame, stage, submission in captures:
        for index, step in enumerate(submission["passes"]):
            ns = nanoseconds(step["elapsed"])
            size = step["logical_bytes"]
            yield {
                "frame": frame, "submission": stage, "index": index, "pass": step["name"],
                "gpu_us": ns / 1000,
                **{key + "_us": nanoseconds(step[key]) / 1000 if step.get(key) else None
                   for key in ("blas", "tlas", "ptlas")},
                "compute_invocations": step.get("compute_invocations"),
                "workgroup": "x".join(map(str, step.get("workgroup") or [])),
                "sync_us": nanoseconds(step["synchronization"]) / 1000,
                "barriers": step["barriers"], "logical_bytes": size,
                "logical_GB_s": round(size / ns, 3) if ns else None,
                "submission_gpu_us": nanoseconds(submission["elapsed"]) / 1000,
                "submission_wait_us": nanoseconds(submission["completion_wait"]) / 1000,
                "grid": "indirect" if step["indirect"] else "x".join(map(str, step["grid"] or [])),
                "resources": " ".join(map(resource, step["resources"])),
                "layout": step["layout"],
            }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    args = parser.parse_args()
    writer = None
    for row in rows(json.loads(args.trace.read_text(encoding="utf-8"))):
        if writer is None:
            writer = csv.DictWriter(sys.stdout, fieldnames=list(row), lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)


if __name__ == "__main__":
    main()
